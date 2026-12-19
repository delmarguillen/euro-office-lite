"""Offline checks for the F1 marker, lock proof and archived transitions."""
import copy
import ctypes
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path, PurePosixPath, PureWindowsPath
from unittest.mock import Mock, patch

import font_generation as fg

EXES = {'linux': '/usr/bin/euro-office-lite',
        'macos': '/Applications/Euro-Office-Lite.app/Contents/MacOS/euro-office-lite',
        'windows': r'C:\Users\Test\AppData\Local\Euro-Office-Lite\euro-office-lite.exe'}


def sample(system, version):
    windows = system == 'windows'
    path = PureWindowsPath if windows else PurePosixPath
    cache = path(r'C:\Users\Test\AppData\Local' if windows else '/test/.cache')
    root = cache / fg.APP_ID / 'fonts'
    generation = '1000-1-0' if version == fg.VERSIONS[0] else '2000-2-0'
    app = EXES[system]
    binaries = fg._binaries(system, app)
    fonts = [dict(path=str(binaries / 'fonts'), mtime_ns=9000, dirs=1, truncated=False)]
    canonical = (fg.PREFIX if windows else '') + str(binaries)
    marker = fg._marker(version, canonical, fonts)
    package = dict(version=version, system=system, arch='x86_64', path=app)
    item = dict(version=version, system=system, arch='x86_64', executable=app, pid=12, root=str(root),
                root_kind='preferred', generation=generation, generation_path=str(root / 'font-generations' / generation),
                root_dev='10', root_ino='9007199254740993', lock_pid=12, lock_proof=fg.PROOFS[system],
                marker=marker, marker_mtime_ns=123456,
                marker_sha256=hashlib.sha256(marker.encode()).hexdigest(), fonts=fonts, binaries=canonical,
                all_fonts_size=15, all_fonts_sha256='a'*64, font_selection_size=20, font_selection_sha256='b'*64,
                fallback_fonts=list(fg._fallback(None, b'no listed fallback')))
    return package, item


class FontGenerationTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name).resolve()

    def test_all_platforms_accept_equal_allfonts_and_reject_reuse(self):
        for system in EXES:
            previous, before = sample(system, fg.VERSIONS[0])
            target, after = sample(system, fg.VERSIONS[1])
            fg.validate_snapshot(json.loads(json.dumps(before)), previous)
            fg.validate_snapshot(after, target)
            fg.validate_transition(before, after)
            reused = dict(after, generation=before['generation'], generation_path=before['generation_path'])
            with self.subTest(system=system), self.assertRaisesRegex(ValueError, 'reused font generation'):
                fg.validate_transition(before, reused)
            stale = dict(after, marker=before['marker'], marker_sha256=before['marker_sha256'])
            with self.assertRaisesRegex(ValueError, 'stale font marker'):
                fg.validate_snapshot(stale, target)
            with self.assertRaisesRegex(ValueError, 'stale font marker'):
                fg.validate_transition(before, stale)

    def test_changed_profile_despite_valid_individual_snapshots(self):
        for system in EXES:
            _, before = sample(system, fg.VERSIONS[0])
            package, after = sample(system, fg.VERSIONS[1])
            path = PureWindowsPath if system == 'windows' else PurePosixPath
            root = path(after['root'])
            changed = [dict(after, root_dev='11'), dict(after, root_ino='9007199254740992')]
            for folder, kind in [(root.parents[1] / 'other' / fg.APP_ID / 'fonts', 'preferred'),
                                 (root.with_name('tmp'), 'fallback')]:
                changed.append(dict(after, root=str(folder), root_kind=kind,
                                    generation_path=str(folder / 'font-generations' / after['generation'])))
            for i, item in enumerate(changed):
                with self.subTest(system=system, mutation=i):
                    fg.validate_snapshot(item, package)
                    with self.assertRaisesRegex(ValueError, 'changed font profile'):
                        fg.validate_transition(before, item)

    def test_unknown_windows_root_cannot_prove_continuity(self):
        package, item = sample('windows', fg.VERSIONS[0])
        with self.assertRaisesRegex(ValueError, 'missing font root inode'):
            fg.validate_snapshot(dict(item, root_ino='0'), package)

    def test_invalid_archive(self):
        package, item = sample('linux', fg.VERSIONS[1])
        for field, value in [('pid', 0), ('root_kind', 'fallback'), ('generation_path', '/other'),
                             ('root_dev', 10), ('root_ino', '0'), ('root_ino', '-1'), ('lock_pid', 99),
                             ('binaries', '/tmp/other'), ('marker_mtime_ns', -1), ('marker_sha256', 'c'*64),
                             ('font_selection_size', 0), ('all_fonts_sha256', ''), ('fonts', []),
                             ('lock_proof', 'newest'), ('fallback_fonts', []), ('arch', 'aarch64')]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                fg.validate_snapshot(dict(item, **{field: value}), package)
        damaged = copy.deepcopy(item)
        damaged['fonts'][0]['mtime_ns'] += 1
        with self.assertRaisesRegex(ValueError, 'stale font marker'):
            fg.validate_snapshot(damaged, package)

    def test_subfolder_fingerprint_depth_and_missing(self):
        directory = self.base / 'fonts'
        (directory / 'a/b/c/d/e').mkdir(parents=True)
        first, missing = fg._fingerprints([directory, self.base / 'absent'])
        self.assertEqual(first['dirs'], 5)
        self.assertTrue(first['truncated'])
        self.assertEqual(missing, dict(path=str(self.base / 'absent'), missing=True))

    def test_missing_and_corrupt_listed_fallback(self):
        js = b'"folder/fallback-fonts/EOLiteSigns.ttf"'
        with self.assertRaisesRegex(ValueError, 'incomplete listed fallback'):
            list(fg._fallback(self.base, js))
        folder = self.base / 'fallback-fonts'
        folder.mkdir()
        (folder / 'EOLiteSigns.ttf').write_bytes(bytes(170404))
        with self.assertRaisesRegex(ValueError, 'wrong fallback font'):
            list(fg._fallback(self.base, js))

    def test_package_paths_and_extended_windows_prefix(self):
        self.assertEqual(str(fg._binaries('linux', EXES['linux'])), '/usr/lib/Euro-Office-Lite/binaries')
        win = fg._binaries('windows', fg.PREFIX + EXES['windows'])
        self.assertEqual(str(win), r'C:\Users\Test\AppData\Local\Euro-Office-Lite\binaries')
        package, item = sample('windows', fg.VERSIONS[1])
        self.assertIn('binaries\t' + fg.PREFIX + str(win) + '\n', item['marker'])
        self.assertEqual(item['fonts'][0]['path'], str(win / 'fonts'))
        with self.assertRaisesRegex(ValueError, 'canonical Windows prefix'):
            fg.validate_snapshot(dict(item, binaries=str(win)), package)
        for js, index in [(b'"/?/C:/Fonts/example.ttf"', b'index'), (b'ordinary', br'\\?\C:\Fonts')]:
            with self.assertRaisesRegex(ValueError, 'extended Windows font paths'):
                fg._check_font_paths('windows', js, index)

    def test_windows_read_only_open_existing(self):
        kernel = Mock()
        kernel.CloseHandle.return_value = 1
        bad = ctypes.c_void_p(-1).value
        path = self.base / 'in-use.lock'
        with patch.object(ctypes, 'WinDLL', create=True, return_value=kernel), \
                patch.object(ctypes, 'get_last_error', create=True, return_value=32) as code:
            kernel.CreateFileW.side_effect = [bad, 11, 12, bad]
            self.assertTrue(fg._windows_lock(path))
            self.assertFalse(fg._windows_lock(path))
            code.return_value = 5
            with self.assertRaisesRegex(LookupError, 'sharing mode'):
                fg._windows_lock(path)
            self.assertEqual([c.args[2] for c in kernel.CreateFileW.call_args_list], [0, 1, 0, 0])
            for call in kernel.CreateFileW.call_args_list:
                self.assertEqual(call.args[1], 0x80000000)
                self.assertEqual(call.args[4], 3)
            self.assertEqual(kernel.CloseHandle.call_count, 2)

    def test_windows_query_requires_one_matching_reader_and_closes_session(self):
        path = self.base / 'in-use.lock'

        def start(session, flags, key):
            self.assertEqual((flags, len(key)), (0, 33))
            session._obj.value = 77
            return 0

        def register(session, n, files, *rest):
            self.assertEqual((session, n, list(files), rest), (77, 1, [str(path)], (0, None, 0, None)))
            return register_error

        def query(session, needed, count, owner, reasons):
            self.assertEqual((session, count._obj.value), (77, 1))
            needed._obj.value = readers
            count._obj.value = min(readers, 1)
            owner._obj.process.pid = reader
            reasons._obj.value = incomplete
            return status

        for reader, readers, status, incomplete, register_error, end_error in [
                (88, 1, 0, 0, 0, 0), (89, 1, 0, 0, 0, 0), (88, 0, 0, 0, 0, 0), (88, 2, 234, 0, 0, 0),
                (88, 1, 5, 0, 0, 0), (88, 1, 0, 1, 0, 0), (88, 1, 0, 0, 5, 0), (88, 1, 0, 0, 0, 5)]:
            rm = Mock(spec=['RmStartSession', 'RmRegisterResources', 'RmGetList', 'RmEndSession'])
            rm.RmStartSession.side_effect = start
            rm.RmRegisterResources.side_effect = register
            rm.RmGetList.side_effect = query
            rm.RmEndSession.return_value = end_error
            with patch.object(ctypes, 'WinDLL', create=True, return_value=rm), \
                    patch.object(fg, '_windows_lock', return_value=True) as lock:
                if reader == 88 and readers == 1 and not any((status, incomplete, register_error, end_error)):
                    self.assertTrue(fg._active(path, 88, 'windows'))
                else:
                    with self.assertRaises(LookupError):
                        fg._active(path, 88, 'windows')
                lock.assert_called_once_with(path)
                rm.RmEndSession.assert_called_once_with(77)
                self.assertEqual(rm.RmGetList.call_count, int(not register_error))

    def test_windows_free_lock_or_unavailable_query(self):
        path = self.base / 'in-use.lock'
        with patch.object(fg, '_windows_lock', return_value=False) as lock, \
                patch.object(ctypes, 'WinDLL', create=True, side_effect=OSError) as load:
            self.assertFalse(fg._active(path, 88, 'windows'))
            load.assert_not_called()
            lock.return_value = True
            with self.assertRaisesRegex(LookupError, 'unavailable'):
                fg._active(path, 88, 'windows')
            load.side_effect = None
            rm = load.return_value
            rm.RmStartSession.return_value = 5
            with self.assertRaisesRegex(LookupError, 'cannot start'):
                fg._active(path, 88, 'windows')
            rm.RmRegisterResources.assert_not_called()
            rm.RmEndSession.assert_not_called()

    def test_mac_lsof_requires_matching_pid_and_inode(self):
        path = self.base / 'in-use.lock'
        path.touch()
        fields = f'p88\nf7\ni{path.stat().st_ino}\n'.encode()
        with patch('subprocess.run', return_value=subprocess.CompletedProcess([], 0, fields)) as run:
            self.assertTrue(fg._unix_owner(path, 88, 'macos'))
            self.assertIn('-a', run.call_args.args[0])
            self.assertFalse(fg._unix_owner(path, 99, 'macos'))
            run.return_value.stdout = b'p88\nf7\ni1\n'
            self.assertFalse(fg._unix_owner(path, 88, 'macos'))

    def test_candidate_roots(self):
        local = self.base / 'local'
        env = dict(LOCALAPPDATA=str(local), TEMP=str(self.base), HOME=str(self.base), XDG_CACHE_HOME='relative')
        with patch.dict(os.environ, env, clear=True):
            windows = dict(fg._roots('windows', 99))
            self.assertEqual(windows[local / fg.APP_ID / 'fonts'], 'preferred')
            self.assertEqual(windows[self.base / 'euro-office-lite'], 'fallback')
            with patch.object(os, 'getuid', create=True, return_value=88):
                self.assertEqual(next(fg._roots('linux', 99))[0], self.base / '.cache' / fg.APP_ID / 'fonts')
                self.assertEqual(next(fg._roots('macos', 99))[0], self.base / 'Library/Caches' / fg.APP_ID / 'fonts')

    @unittest.skipUnless(sys.platform == 'linux', 'real /proc lock evidence')
    def test_real_flock_and_snapshot_without_writes(self):
        import fcntl
        package, _ = sample('linux', fg.VERSIONS[1])
        root = self.base / fg.APP_ID / 'tmp'
        root.mkdir(mode=0o700, parents=True)
        old = root / 'font-generations' / '100-1-0'
        new = old.with_name('999-2-0')
        old.mkdir(parents=True)
        new.mkdir()
        binaries = self.base / 'binaries'
        fonts = binaries / 'fonts'
        fonts.mkdir(parents=True)
        marker = fg._marker(package['version'], str(binaries), list(fg._fingerprints([fonts])))
        (old / '.fonts_generated').write_bytes(marker.encode())
        (old / 'AllFonts.js').write_bytes(b'fixture')
        (old / 'font_selection.bin').write_bytes(b'index')
        lock = old / 'in-use.lock'
        lock.touch()
        pid = os.getpid()
        with patch('font_generation._roots', return_value=[(root, 'fallback')]), \
                patch('font_generation._binaries', return_value=binaries), \
                patch('font_generation._font_dirs', return_value=[fonts]), lock.open('rb') as held:
            with self.assertRaisesRegex(LookupError, 'found 0'):
                fg.snapshot(package, pid)
            self.assertFalse((new / 'in-use.lock').exists())
            fcntl.flock(held, fcntl.LOCK_SH)
            with self.assertRaises(LookupError):
                fg.snapshot(package, 2147483647)
            observed = fg.snapshot(package, pid)
            self.assertEqual(observed['generation'], old.name)
            self.assertEqual(observed['root_kind'], 'fallback')
            self.assertEqual(observed['root_dev'], str(root.stat().st_dev))
            self.assertEqual(observed['root_ino'], str(root.stat().st_ino))
            self.assertEqual(observed['lock_pid'], pid)
            with patch.object(fg, '_root_id', side_effect=[('10', '1'), ('10', '2')]), \
                    self.assertRaisesRegex(LookupError, 'changed while sampling'):
                fg.snapshot(package, pid)
            self.assertEqual(observed['marker'], marker)
            self.assertEqual(observed['font_selection_size'], 5)
            with self.assertRaisesRegex(ValueError, 'stale font marker'):
                fg.snapshot(dict(package, version=fg.VERSIONS[0]), pid)
            other = new / 'in-use.lock'
            other.touch()
            with other.open('rb') as another, self.assertRaisesRegex(LookupError, 'found 2'):
                fcntl.flock(another, fcntl.LOCK_SH)
                fg.snapshot(package, pid)


if __name__ == '__main__':
    unittest.main()
