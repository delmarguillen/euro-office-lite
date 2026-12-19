"""Offline checks. No Windows, GUI, installer, network or Poppler needed."""
import ctypes
import json
import os
import struct
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

import journey
import journey_controls
import journey_windows as win
from fetch_release import sha256_of
from release_plan import REPO, filename
from release_results import CHECKS

MACHINES = {'x86_64': (0x8664, 'X64'), 'aarch64': (0xaa64, 'ARM64')}
DIGESTS = {'x86_64': {'previous': 'a'*64, 'target': 'b'*64},
           'aarch64': {'previous': 'c'*64, 'target': 'd'*64}}


class WindowsJourneyTest(unittest.TestCase):
    def setUp(self):
        major = int(journey.TAGS['target'][1:].split('.')[0])
        self.other_target = f'v{major + 1}.0.0-alpha'
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        manifest = {}
        for index, arch in enumerate(('x86_64', 'aarch64')):
            manifest[arch] = {}
            for number, (role, tag) in enumerate(journey.TAGS.items(), 15):
                path = self.root / filename('windows', arch, tag)
                path.write_bytes(path.name.encode())
                manifest[arch][role] = dict(repo=REPO, tag=tag, name=path.name, release_id=number,
                                            asset_id=10 * number + index, size=path.stat().st_size,
                                            sha256=sha256_of(path))
        self.manifest = manifest
        env = dict(HARNESS_JOURNEYS='1', HARNESS_MODE='release',
                   HARNESS_PAGE_INPUT='cdp', HARNESS_RELEASE=journey.TAGS['target'], HARNESS_PREVIOUS=journey.TAGS['previous'],
                   HARNESS_MANIFEST=json.dumps(manifest), RUNNER_TEMP=temp.name)
        kernel = Mock()
        kernel.IsWow64Process2.side_effect = self.wow64
        for change in (patch.dict(os.environ, env, clear=True), patch('journey_windows.sys', platform='win32'),
                       patch('journey_controls.nsis_binary_sha256', side_effect=self.payload_digest),
                       patch('journey_windows.ctypes.WinDLL', return_value=kernel, create=True),
                       patch('journey_windows.shutil.which', return_value='tool')):
            change.start()
            self.addCleanup(change.stop)
        self.select('x86_64')

    def payload_digest(self, path, arch):
        for role, entry in self.manifest[arch].items():
            if path.name == entry['name']:
                return DIGESTS[arch][role]
        self.fail('unexpected NSIS for ' + arch)

    def select(self, arch, process=0):
        self.host, self.process = MACHINES[arch][0], process
        self.selected = self.manifest[arch]
        self.files = [self.root / self.selected[k]['name'] for k in ('previous', 'target')]
        os.environ['HARNESS_ARCH'] = arch

    def wow64(self, handle, process, host):
        for pointer, code in ((process, self.process), (host, self.host)):
            ctypes.cast(pointer, ctypes.POINTER(ctypes.c_ushort))[0] = code
        return 1

    def test_native_selection_and_keep_with_emulated_python(self):
        for arch, process in [('x86_64', 0), ('aarch64', 0), ('aarch64', 0x8664)]:
            with self.subTest(arch=arch, process=process):
                self.select(arch, process)
                self.assertEqual(win.preflight(*self.files, local=True), self.selected)
                result, packages = self.records()
                (self.root / 'upgrade.json').write_text(json.dumps(result))
                with patch.dict(os.environ, CI='true', RUNNER_ARCH=MACHINES[arch][1]):
                    selected = win.preflight(*self.files)
                    self.assertEqual(win.verify_keep(self.root, *self.files, selected, False), packages)

    def test_wrong_or_unknown_host_and_emulation(self):
        for host, process in [(0x8664, 0x014c), (0x8664, 0x8664), (0xaa64, 0x014c),
                              (0xaa64, 0x01c4), (0x014c, 0), (0, 0)]:
            self.host, self.process = host, process
            with self.subTest(host=host, process=process), self.assertRaisesRegex(ValueError, 'unsupported'):
                win.native_arch()
        with patch.object(self, 'host', 0xaa64), self.assertRaisesRegex(ValueError, 'HARNESS_ARCH'):
            win.preflight(*self.files)

    def test_pe_must_match_host_even_when_python_is_emulated(self):
        exe = self.root / 'euro-office-lite.exe'
        info = dict(exe=str(exe), version=journey.TAGS['target'][1:], arguments='args')
        for arch in MACHINES:
            self.select(arch, 0x8664 if arch == 'aarch64' else 0)
            for image, (machine, _) in MACHINES.items():
                exe.write_bytes(b'MZ' + bytes(58) + struct.pack('<I4sH', 64, b'PE\0\0', machine))
                target = dict(self.selected['target'], arch=arch, binary_sha256=sha256_of(exe))
                with self.subTest(host=arch, image=image), patch('journey_windows.powershell',
                                                              return_value=json.dumps(info).encode()):
                    if arch == image:
                        self.assertEqual(win.installed(target), (exe, 'args'))
                    else:
                        with self.assertRaisesRegex(ValueError, 'executable architecture'):
                            win.installed(target)

    def test_each_nsis_and_manifest_must_match_host(self):
        for arch, other in [('x86_64', 'aarch64'), ('aarch64', 'x86_64')]:
            self.select(arch)
            for index, role in enumerate(('previous', 'target')):
                mixed = self.files.copy()
                mixed[index] = self.root / self.manifest[other][role]['name']
                with self.subTest(arch=arch, role=role), self.assertRaisesRegex(ValueError, 'package name'):
                    win.preflight(*mixed)
                altered = json.loads(os.environ['HARNESS_MANIFEST'])
                altered[arch][role]['sha256'] = self.manifest[other][role]['sha256']
                with patch.dict(os.environ, HARNESS_MANIFEST=json.dumps(altered)), \
                        self.assertRaisesRegex(ValueError, 'package digest'):
                    win.preflight(*self.files)

    def test_preflight_rejects_swaps_and_modified_installers(self):
        previous, target = self.files
        self.assertEqual(win.preflight(previous, target), self.selected)
        with self.assertRaisesRegex(ValueError, 'package name'):
            win.preflight(target, previous)
        target.write_bytes(previous.read_bytes())
        with self.assertRaisesRegex(ValueError, 'package digest'):
            win.preflight(previous, target)

    def test_preflight_requires_native_release_cdp_and_opt_in(self):
        for key, value in [('HARNESS_MODE', 'build'), ('HARNESS_ARCH', 'aarch64'), ('RUNNER_ARCH', 'ARM64'),
                           ('HARNESS_PAGE_INPUT', 'keys'), ('HARNESS_JOURNEYS', '0'), ('HARNESS_PACKAGE', 'msix'),
                           ('HARNESS_PREVIOUS', journey.TAGS['target']), ('HARNESS_RELEASE', self.other_target)]:
            with self.subTest(key=key), patch.dict(os.environ, {key: value}), self.assertRaises(ValueError):
                win.preflight(*self.files)
        with patch('journey_windows.sys', platform='linux'), self.assertRaisesRegex(ValueError, 'native'):
            win.preflight(*self.files)
        with patch('journey_windows.ctypes.WinDLL') as kernel, self.assertRaisesRegex(ValueError, 'cannot determine'):
            kernel.return_value.IsWow64Process2.return_value = 0
            win.preflight(*self.files)

    def test_local_validation_is_never_ci(self):
        win.preflight(*self.files, local=True)
        for key in ('GITHUB_ACTIONS', 'CI', 'GITHUB_RUN_ID', 'GITHUB_SHA'):
            with self.subTest(key=key), patch.dict(os.environ, {key: '1'}), self.assertRaisesRegex(ValueError, 'CI'):
                win.preflight(*self.files, local=True)

    def records(self):
        checks = [dict(check=key, ok=True, expected_ok=True) for key in CHECKS]
        result = dict(from_id='org.euro-office.lite', to_id='org.euro-office.lite', lost='', verdict='ok', checks=checks)
        packages = {}
        for key, role in [('from', 'previous'), ('to', 'target')]:
            digest = DIGESTS[os.environ['HARNESS_ARCH']][role]
            entry = self.selected[role]
            data = dict(entry, role=role, version=entry['tag'][1:], arch=os.environ['HARNESS_ARCH'], system='windows',
                        path=r'C:\Apps\euro-office-lite.exe', binary_sha256=digest)
            (self.root / f'official-{role}.json').write_text(json.dumps(data))
            packages[role] = data
            result[key] = entry['name']
            result[key + '_binary_sha256'] = digest
        return result, packages

    def test_bom_fresh_and_qualified_keep_are_distinct(self):
        result, packages = self.records()
        path = self.root / 'upgrade.json'
        path.write_text(json.dumps(result), encoding='utf-8-sig')
        self.assertEqual(win.verify_keep(self.root, *self.files, self.selected, False), packages)
        path.write_text(json.dumps(dict(result, official=packages, coverage_errors=[])))
        with self.assertRaisesRegex(ValueError, 'fresh keep'):
            win.verify_keep(self.root, *self.files, self.selected, False)
        self.assertEqual(win.verify_keep(self.root, *self.files, self.selected, True), packages)
        with patch('journey_controls.nsis_binary_sha256', return_value='c'*64), self.assertRaisesRegex(ValueError, 'NSIS'):
            win.verify_keep(self.root, *self.files, self.selected, True)
        path.write_text(json.dumps(dict(result, official=packages, coverage_errors=['missing'])))
        with self.assertRaisesRegex(ValueError, 'coverage'):
            win.verify_keep(self.root, *self.files, self.selected, True)

    def test_windows_replay_requires_both_identities(self):
        result, packages = self.records()
        for role in ('previous', 'target'):
            for key, value in [('arch', 'aarch64'), ('system', 'linux'), ('binary_sha256', 'c'*64)]:
                changed = dict(packages)
                changed[role] = dict(packages[role], **{key: value})
                with self.subTest(role=role, key=key), self.assertRaises(ValueError):
                    journey_controls.verify_replay(result, changed, *self.files, system='windows', local=True)

    def test_matching_reports_cannot_substitute_a_foreign_pe(self):
        for arch, other in [('x86_64', 'aarch64'), ('aarch64', 'x86_64')]:
            self.select(arch)
            for key, role in [('from', 'previous'), ('to', 'target')]:
                result, packages = self.records()
                packages[role]['binary_sha256'] = result[key + '_binary_sha256'] = DIGESTS[other][role]
                result.update(official=packages, coverage_errors=[])
                with self.subTest(arch=arch, role=role), self.assertRaisesRegex(ValueError, 'wrong NSIS executable'):
                    journey_controls.verify_replay(result, packages, *self.files, system='windows')

    def test_ci_requires_matching_runner_for_preflight_and_replay(self):
        for arch, other in [('x86_64', 'aarch64'), ('aarch64', 'x86_64')]:
            self.select(arch)
            result, packages = self.records()
            result.update(official=packages, coverage_errors=[])
            for runner in (None, '', 'X86', MACHINES[other][1]):
                with self.subTest(arch=arch, runner=runner), patch.dict(os.environ, GITHUB_ACTIONS='true'):
                    if runner is not None:
                        os.environ['RUNNER_ARCH'] = runner
                    with self.assertRaisesRegex(ValueError, 'RUNNER_ARCH'):
                        win.preflight(*self.files)
                    with self.assertRaisesRegex(ValueError, 'RUNNER_ARCH'):
                        journey_controls.verify_replay(result, packages, *self.files, system='windows')
            with patch.dict(os.environ, CI='true', RUNNER_ARCH=MACHINES[arch][1]):
                with patch.dict(os.environ, HARNESS_MANIFEST=''), self.assertRaisesRegex(ValueError, 'manifest'):
                    journey_controls.verify_replay(result, packages, *self.files, system='windows')
                del os.environ['HARNESS_ARCH']
                with self.assertRaisesRegex(ValueError, 'HARNESS_ARCH'):
                    journey_controls.verify_replay(result, packages, *self.files, system='windows')

    def test_archived_replay_and_cross_architecture_mismatch(self):
        for arch, other in [('x86_64', 'aarch64'), ('aarch64', 'x86_64')]:
            self.select(arch)
            result, packages = self.records()
            result.update(official=packages, coverage_errors=[])
            with patch.dict(os.environ, {}, clear=True):
                journey_controls.verify_replay(result, packages, *self.files, system='windows')
                for env in (dict(HARNESS_ARCH=other), dict(RUNNER_ARCH=MACHINES[other][1])):
                    with patch.dict(os.environ, env), self.assertRaises(ValueError):
                        journey_controls.verify_replay(result, packages, *self.files, system='windows')
            for role in ('previous', 'target'):
                altered = json.loads(os.environ['HARNESS_MANIFEST'])
                altered[arch][role]['asset_id'] += 1000
                with patch.dict(os.environ, HARNESS_MANIFEST=json.dumps(altered)), \
                        self.assertRaisesRegex(ValueError, 'manifest mismatch'):
                    journey_controls.verify_replay(result, packages, *self.files, system='windows')

    def test_actions_origin_and_cross_system_replay(self):
        _, packages = self.records()
        report = dict(source='upgrade', packages=packages, run='81', sha='a'*40, attempt='2')
        env = dict(HARNESS_SYSTEM='windows', GITHUB_ACTIONS='true', GITHUB_RUN_ID='81',
                   GITHUB_SHA='a'*40, GITHUB_RUN_ATTEMPT='2')
        with patch.dict(os.environ, env):
            self.assertFalse(journey_controls.verify_origin(report))
            for key in ('run', 'sha', 'attempt'):
                with self.subTest(key=key), self.assertRaisesRegex(ValueError, 'wrong Actions ' + key):
                    journey_controls.verify_origin(dict(report, **{key: 'other'}))
            with self.assertRaisesRegex(ValueError, 'local validation'):
                journey_controls.verify_origin(dict(report, source='local-validation', run='local'))
            del os.environ['GITHUB_RUN_ATTEMPT']
            with self.assertRaisesRegex(ValueError, 'wrong Actions attempt'):
                journey_controls.verify_origin(report)
            packages['target']['system'] = 'linux'
            with self.assertRaisesRegex(ValueError, 'wrong replay system'):
                journey_controls.verify_origin(report)

    def test_wrong_pdf_does_not_leave_raw_words(self):
        pdf = self.root / 'export.pdf'
        xml = b'<doc><page><word>private</word></page></doc>'
        with patch('journey.subprocess.check_output', return_value=xml) as poppler:
            with self.assertRaisesRegex(ValueError, '^wrong PDF text$'):
                journey.verify_pdf('docx', '12345678', pdf)
            self.assertFalse(pdf.with_suffix('.html').exists())
            self.assertEqual(poppler.call_args.kwargs['stderr'], subprocess.DEVNULL)

    def adapter(self):
        self.doc = self.root / 'docx-12345678.docx'
        exe = self.root / 'euro-office-lite.exe'
        exe.write_bytes(b'fixture')
        target = dict(path=str(exe), binary_sha256=sha256_of(exe))
        with patch('journey_windows.installed', return_value=(exe, 'args')):
            adapter = win.Windows(target, False)
            with self.assertRaisesRegex(ValueError, 'installed executable'):
                win.Windows(dict(target, path='different'), False)
        adapter.process = Mock(pid=123, args=[str(exe), str(self.doc)])
        adapter.process.poll.return_value = None
        adapter.binding = 'A'*64
        adapter.doc, adapter.launch = self.doc, 'open'
        return adapter

    def test_process_exit_path_and_digest(self):
        app = self.adapter()
        self.assertEqual(app.verify(123, self.doc), app.target['binary_sha256'])
        with self.assertRaisesRegex(ValueError, 'editor process'):
            app.verify(321, self.doc)
        with self.assertRaisesRegex(ValueError, 'command line'):
            app.verify(123, self.root / 'other.docx')
        app.exe.write_bytes(b'changed')
        with self.assertRaisesRegex(ValueError, 'running binary'):
            app.verify(123, self.doc)
        app.process.poll.return_value = 0
        with self.assertRaisesRegex(ValueError, 'editor process'):
            app.verify(123, self.doc)

    def test_save_and_timeout_fail_closed_without_retry(self):
        with patch('journey_windows.subprocess.run') as run:
            for code, reason in [(4, 'save-key-failed'), (5, 'save-not-written')]:
                run.return_value.returncode = code
                with self.assertRaisesRegex(journey.JourneyBlocked, reason):
                    win.powershell('save')
            run.return_value.returncode = 3
            run.return_value.stdout = b'export-no-dialog\r\n'
            with self.assertRaisesRegex(journey.JourneyBlocked, 'export-no-dialog'):
                win.powershell('export')
            run.return_value.stdout = b'unlisted-private-data'
            with self.assertRaisesRegex(journey.JourneyBlocked, 'PowerShell exit 3'):
                win.powershell('probe')
            run.side_effect = subprocess.TimeoutExpired('private', 230)
            with self.assertRaisesRegex(journey.JourneyBlocked, 'export timed out'):
                win.powershell('export')
            self.assertEqual(run.call_count, 5)
            self.assertEqual(run.call_args.kwargs['timeout'], 230)

    def test_only_validated_probe_text_is_saved(self):
        app = self.adapter()
        path = self.root / 'state.txt'
        with patch('journey_windows.powershell') as ps:
            for text, error in [('PROBE-ERROR private', journey.JourneyBlocked), ('private', ValueError)]:
                ps.return_value = text.encode()
                with self.assertRaises(error) as caught:
                    app.read_state(self.doc, 'docx', '12345678')
                self.assertNotIn('private', str(caught.exception))
                self.assertFalse(path.exists())
            ps.return_value = b'\xef\xbb\xbfpages=1\r\ntext=Reference 12345678\r\ntext=Report Edit12345678\r\n'
            state = app.read_state(self.doc, 'docx', '12345678')
            self.assertEqual(state, path.read_text())
            ps.assert_called_with('probe', self.doc, 123, binding=app.binding)

    def test_page_binding_is_per_open_and_not_in_the_probe(self):
        app = self.adapter()
        proc, app.process = app.process, None
        with patch('journey_windows.installed', return_value=(app.exe, 'args')), \
                patch('journey_windows.subprocess.Popen', return_value=proc), \
                patch('journey_windows.powershell') as ps:
            ps.return_value = b'B'*64 + b'\r\n'
            app.action('open', self.doc, '')
            app.action('edit', self.doc, '12345678')
            ps.assert_called_with('edit', self.doc, 123, '12345678', binding='B'*64)
            app.action('title', self.doc, '')
            ps.assert_called_with('probe', self.doc, 123, binding='B'*64)
            proc.wait.return_value = 0
            app.action('close', self.doc, 'open')
            ps.return_value = b'C'*64
            app.action('reopen', self.doc, '')
            app.action('read', self.doc, '')
            ps.assert_called_with('read', self.doc, 123, None, binding='C'*64)

    def test_forced_exit_does_not_pass(self):
        app = self.adapter()
        proc = app.process
        proc.wait.return_value = 1
        with patch('journey_windows.powershell', side_effect=journey.JourneyBlocked('timeout')):
            self.assertEqual(app.cleanup(), {'close': 'forced', 'exit': 1})
        proc.kill.assert_called_once_with()
        with self.assertRaisesRegex(ValueError, 'abnormal process exit'):
            journey.exit_status(self.root, 'open')

    def test_binary_pbm_crlf_header(self):
        rows = [[(0, 0, 8, 1)]]
        journey.check_lines(b'P4\r\n8 1\r\n\xff', rows, 8, 1)
        with self.assertRaisesRegex(ValueError, 'invalid monochrome'):
            journey.check_lines(b'P4\r\n8 1\r\n\xff\x00', rows, 8, 1)


if __name__ == '__main__':
    unittest.main()
