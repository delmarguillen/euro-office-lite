"""Contract checks without a GUI, disk image mount, network or installed app."""
import copy
import json
import os
import plistlib
import shutil
import struct
import subprocess
import tempfile
import unittest
import zlib
from pathlib import Path
from unittest.mock import Mock, patch

import journey
import journey_controls as controls
import journey_macos as mac
from fetch_release import sha256_of
from mac import dmg
from release_plan import REPO, filename
from release_results import CHECKS

ARCHES = {'x86_64': ('X64', 0x1000007), 'aarch64': ('ARM64', 0x100000c)}
EXE = str(dmg.APP / 'Contents/MacOS/euro-office-lite')
NODE = shutil.which('node')


def png(value=0, *, width=900, height=600, rows=600, mode=0):
    def chunk(kind, payload):
        return struct.pack('>I', len(payload)) + kind + payload + struct.pack('>I', zlib.crc32(kind + payload))

    header = struct.pack('>IIBBBBB', width, height, 8, 2, 0, 0, 0)
    raster = zlib.compress((bytes([mode]) + bytes([value]) * (width * 3)) * rows)
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', header) + chunk(b'IDAT', raster[:20])
            + chunk(b'IDAT', raster[20:]) + chunk(b'IEND', b''))


class MacContract(unittest.TestCase):
    def setUp(self):
        major = int(journey.TAGS['target'][1:].split('.')[0])
        self.other_target = f'v{major + 1}.0.0-alpha'
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.manifest = {}
        for i, arch in enumerate(ARCHES):
            self.manifest[arch] = {}
            for number, (role, tag) in enumerate(journey.TAGS.items(), 15):
                path = self.root / filename('macos', arch, tag)
                path.write_bytes(path.name.encode())
                self.manifest[arch][role] = dict(repo=REPO, tag=tag, name=path.name, release_id=number,
                                                  asset_id=10*number+i, size=path.stat().st_size,
                                                  sha256=sha256_of(path))
        env = dict(HARNESS_MODE='release', HARNESS_SYSTEM='macos', HARNESS_JOURNEYS='1',
                   HARNESS_PREVIOUS=journey.TAGS['previous'], HARNESS_RELEASE=journey.TAGS['target'],
                   HARNESS_MANIFEST=json.dumps(self.manifest), RUNNER_TEMP=work.name,
                   GITHUB_SHA='a'*40, GITHUB_RUN_ID='123', GITHUB_RUN_ATTEMPT='1')
        context = patch.dict(os.environ, env, clear=True)
        context.start()
        self.addCleanup(context.stop)
        self.select('x86_64')

    def select(self, arch):
        os.environ.update(HARNESS_ARCH=arch, RUNNER_ARCH=ARCHES[arch][0])
        self.files = [self.root / self.manifest[arch][role]['name'] for role in journey.TAGS]
        checks = [dict(check=k, ok=True, expected_ok=True) for k in CHECKS]
        self.result = dict(lost='', verdict='ok', checks=checks, from_id=dmg.IDENTIFIER, to_id=dmg.IDENTIFIER)
        self.packages = {}
        for key, role, digest in [('from', 'previous', 'b'*64), ('to', 'target', 'c'*64)]:
            item = self.manifest[arch][role]
            data = dict(item, role=role, arch=arch, system='macos', path=EXE, signature='Developer ID',
                        version=item['tag'][1:], binary_sha256=digest)
            self.packages[role] = data
            (self.root / f'official-{role}.json').write_text(json.dumps(data))
            self.result[key] = item['name']
            self.result[key + '_binary_sha256'] = digest
        (self.root / 'upgrade.json').write_text(json.dumps(self.result))

    def test_native_only(self):
        with patch('journey_macos.sys', platform='darwin'), patch('journey_macos.os.uname', create=True) as uname, \
                patch('journey_macos.subprocess.check_output') as sysctl:
            for machine, arch in [('x86_64', 'x86_64'), ('arm64', 'aarch64')]:
                sysctl.return_value = b'0\n'
                uname.return_value.machine = machine
                self.assertEqual(mac.native_arch(), arch)
            uname.return_value.machine = 'x86_64'
            sysctl.return_value = b'1\n'
            with self.assertRaisesRegex(ValueError, 'translated'):
                mac.native_arch()

    def test_preflight_both_architectures_and_swapped_images(self):
        for arch in ARCHES:
            self.select(arch)
            with patch('journey_macos.native_arch', return_value=arch), \
                    patch('journey_macos.shutil.which', return_value='tool'), patch('journey_macos.check_signature') as signed:
                mac.preflight(*self.files)
                self.assertEqual([call.args[0] for call in signed.call_args_list], self.files)
                signed.reset_mock()
                with self.assertRaisesRegex(ValueError, 'package name'):
                    mac.preflight(*reversed(self.files))
                signed.assert_not_called()
                for key, wrong in [('HARNESS_JOURNEYS', '0'), ('RUNNER_ARCH', 'other'), ('HARNESS_MODE', 'build'),
                                   ('HARNESS_PREVIOUS', journey.TAGS['target']), ('HARNESS_RELEASE', self.other_target),
                                   ('HARNESS_MAC_APP', '/tmp/other')]:
                    with patch.dict(os.environ, {key: wrong}), self.assertRaises(ValueError):
                        mac.preflight(*self.files)
                self.files[1].write_bytes(b'x' * self.files[1].stat().st_size)
                with self.assertRaisesRegex(ValueError, 'digest'):
                    mac.preflight(*self.files)
                signed.assert_not_called()

    def test_failed_signature_blocks_the_image(self):
        failure = subprocess.CalledProcessError(1, 'codesign')
        with patch('subprocess.run', side_effect=failure) as run, self.assertRaises(subprocess.CalledProcessError):
            dmg.check_image(self.files[1], self.packages['target'])
        run.assert_called_once_with(['codesign', '--verify', '--strict', self.files[1]], check=True, timeout=60)

    @unittest.skipUnless(Path('/bin/bash').is_file(), 'needs bash')
    def test_reopened_slide_uses_capture_without_search_or_keys(self):
        # The first open already handled the one-time tip. An absent label can
        # take longer to search for than the entire read deadline.
        script = self.root / 'journey.sh'
        shutil.copyfile(journey.HERE / 'mac/journey.sh', script)
        (self.root / 'lib.sh').write_text(r"""
app_pids() { echo 51; }
check_running_binary() { [[ $1 == 51 ]]; }
window_lines() { printf 'AXStandardWindow\tslide.pptx\n'; }
close_feature_tip() { exit 77; }
chord_statements() { exit 78; }
sleep() { :; }
osascript() {
    if [[ $1 == -l ]]; then echo 445; fi
}
screencapture() {
    [[ $* == "-x -o -l 445 -t png "* ]] || return 1
    printf 'test' > "${!#}"
}
""")
        doc = self.root / 'slide.pptx'
        command = ['/bin/bash', script, 'read', doc, '51', '']
        subprocess.run(command, check=True, timeout=5)
        self.assertEqual((self.root / 'window.txt').read_text(), '51 445\n')
        self.assertEqual((self.root / 'reopened.png').read_bytes(), b'test')
        self.assertEqual(subprocess.run(command, timeout=5).returncode, 6)
        self.assertEqual(subprocess.run(command[:4] + ['99', ''], timeout=5).returncode, 9)

    def test_attach_timeout_after_mount_detaches_and_retains_failure(self):
        for detach_fails in (False, True):
            mount = self.root / str(detach_fails)
            mount.mkdir()
            timeout = subprocess.TimeoutExpired('attach', 90)
            detached = subprocess.CalledProcessError(1, 'detach') if detach_fails else None
            with patch('mac.dmg.check_signature'), patch('tempfile.mkdtemp', return_value=str(mount)), \
                    patch.object(type(mount), 'is_mount', side_effect=[True, False]), \
                    patch('subprocess.run', side_effect=[timeout, detached]) as run:
                error = detached if detach_fails else timeout
                with self.assertRaises(type(error)) as caught:
                    dmg.check_image(self.files[1], self.packages['target'])
                self.assertIs(caught.exception, error)
                self.assertEqual(run.call_count, 2)
                run.assert_called_with(['hdiutil', 'detach', mount], check=True, timeout=60)
                self.assertEqual(mount.exists(), detach_fails)

    def test_attach_timeout_without_mount_does_not_detach(self):
        mount = self.root / 'unused'
        mount.mkdir()
        with patch('mac.dmg.check_signature'), patch('tempfile.mkdtemp', return_value=str(mount)), \
                patch('subprocess.run', side_effect=subprocess.TimeoutExpired('attach', 90)) as run:
            with self.assertRaises(subprocess.TimeoutExpired):
                dmg.check_image(self.files[1], self.packages['target'])
            self.assertEqual(run.call_count, 1)
            self.assertFalse(mount.exists())

    @unittest.skipUnless(NODE, 'Node needed to mock Quartz without a GUI')
    def test_click_rechecks_the_front_window_after_moving(self):
        script = (journey.HERE / 'mac/click.js').read_text(encoding='utf-8')
        probe = """
const assert = require('assert');
// JXA returns an opaque CFArrayRef. Only a bridged NSArray can be unwrapped.
const ObjC = {import() {}, castRefToObject: ref => ref.value, deepUnwrap: value => value};
const box = {X: 0, Y: 0, Width: 100, Height: 100};
const win = pid => ({kCGWindowOwnerPID: pid, kCGWindowBounds: box, kCGWindowLayer: 0, kCGWindowAlpha: 1});
let overlay = {...win(22), kCGWindowLayer: 20};
const Ref = () => [];
let hitPid = 11, axError = 0;
const hitElement = {};
let events = [], windows = [overlay, win(11)];
const $ = {CGEventCreateMouseEvent: (_, type) => type, CGEventPost: (_, event) => events.push(-event),
           CGEventPostToPid: (pid, event) => {assert.strictEqual(pid, 11); events.push(event);},
           AXUIElementCreateSystemWide: () => ({}),
           AXUIElementCopyElementAtPosition: (_, x, y, out) => {out[0] = hitElement; return axError;},
           AXUIElementGetPid: (e, out) => {assert.strictEqual(e, hitElement); out[0] = hitPid; return 0;},
           NSWorkspace: {sharedWorkspace: {frontmostApplication: {processIdentifier: 11}}},
           CGWindowListCopyWindowInfo: () => ({value: windows})};
let delay = () => {};
// Load click.js
run(['10', '20', '11']);
assert.deepStrictEqual(events, [5, 1, 2]);
events = [];
run(['10', '20', '11', 'canvas']);
assert.deepStrictEqual(events, [-5, -1, -2]);
events = [];
axError = -25200;
assert.throws(() => run(['10', '20', '11', 'canvas']), /not owned/);
assert.deepStrictEqual(events, []);
axError = 0;
delay = () => { hitPid = 22; };
assert.throws(() => run(['10', '20', '11', 'canvas']), /not owned/);
assert.deepStrictEqual(events, [-5]);
events = [];
delay = () => { windows = [win(22), win(11)]; };
assert.throws(() => run(['10', '20', '11']), /not owned/);
assert.deepStrictEqual(events, [5]);
events = [];
windows = [win(11)];
$.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier = 22;
assert.throws(() => run(['10', '20', '11']), /frontmost/);
assert.deepStrictEqual(events, []);
run(['10', '20']);
assert.deepStrictEqual(events, [-5, -1, -2]);
"""
        subprocess.run([NODE, '-e', probe.replace('// Load click.js', script)], check=True, timeout=10)

    def test_bundle_executable_and_signature(self):
        app = self.root / 'Lite.app'
        exe = app / 'Contents/MacOS/euro-office-lite'
        exe.parent.mkdir(parents=True)
        info = dict(CFBundleIdentifier=dmg.IDENTIFIER, CFBundleShortVersionString=journey.TAGS['target'][1:],
                    CFBundleExecutable=exe.name)
        (app / 'Contents/Info.plist').write_bytes(plistlib.dumps(info))
        for arch, (_, code) in ARCHES.items():
            self.select(arch)
            exe.write_bytes(struct.pack('<4sI', b'\xcf\xfa\xed\xfe', code))
            entry = dict(self.packages['target'], binary_sha256=sha256_of(exe))
            with patch('subprocess.run') as verify:
                self.assertEqual(dmg.check_bundle(app, entry), exe)
                self.assertEqual(verify.call_args.args[0][-1], str(app))
                self.assertIn('-R', verify.call_args.args[0])
                self.assertTrue(verify.call_args.kwargs['check'])
            other = 'aarch64' if arch == 'x86_64' else 'x86_64'
            for key, wrong in [('arch', other), ('binary_sha256', '0'*64), ('signature', 'unsigned'),
                               ('path', '/tmp/' + exe.name), ('version', journey.TAGS['previous'][1:])]:
                with self.subTest(key=key), self.assertRaises(ValueError):
                    dmg.check_bundle(app, dict(entry, **{key: wrong}))

    def test_keep_and_qualified_replay(self):
        for arch in ARCHES:
            self.select(arch)
            with patch('mac.dmg.check_image') as check:
                self.assertEqual(mac.verify_keep(self.root, *self.files), self.packages)
                self.assertEqual(check.call_count, 2)
                with self.assertRaisesRegex(ValueError, 'official packages'):
                    controls.verify_replay(self.result, self.packages, *self.files, system='macos')
                result = dict(self.result, official=self.packages, coverage_errors=[])
                controls.verify_replay(result, self.packages, *self.files, system='macos')
                with patch.dict(os.environ, RUNNER_ARCH='wrong'), self.assertRaisesRegex(ValueError, 'RUNNER_ARCH'):
                    controls.verify_replay(result, self.packages, *self.files, system='macos')
                for key in ('from', 'to'):
                    wrong = dict(result, **{key + '_binary_sha256': '0'*64})
                    with self.assertRaisesRegex(ValueError, 'wrong keep binary'):
                        controls.verify_replay(wrong, self.packages, *self.files, system='macos')

    def test_real_child_identity_and_exit(self):
        exe = self.root / 'app'
        exe.write_bytes(b'fixture')
        doc = self.root / 'example.docx'
        proc = Mock(pid=101, args=[str(exe), str(doc)])
        proc.poll.return_value = None
        proc.wait.return_value = 9
        with patch('journey_macos.check_bundle', return_value=exe), patch('journey_macos.gui'), \
                patch('subprocess.Popen', return_value=proc), patch('subprocess.check_output') as ps:
            ps.return_value = os.fsencode(exe)
            app = mac.Mac(dict(binary_sha256=sha256_of(exe)))
            app.action('open', doc, '')
            with self.assertRaisesRegex(ValueError, 'wrong editor process'):
                app.verify(102, doc)
            ps.return_value = b'/other/path'
            with self.assertRaisesRegex(ValueError, 'process executable'):
                app.verify(101, doc)
            ps.return_value = os.fsencode(exe)
            app.action('close', doc, 'open')
            with self.assertRaisesRegex(ValueError, 'abnormal process exit'):
                journey.exit_status(self.root, 'open')

    def test_no_capture_or_dialog_is_blocked(self):
        for status, reason in [(6, 'capture'), (7, 'Save dialog'), (8, 'rejected path'), (11, 'preexisting PDF')]:
            with patch('subprocess.run', return_value=Mock(returncode=status, stderr=b'private')), \
                    self.assertRaisesRegex(journey.JourneyBlocked, reason):
                mac.gui('read' if status == 6 else 'export', self.root / 'file.docx', 111)

    def test_png_structure_and_bounded_raster(self):
        path = self.root / 'image.png'
        valid = png()
        path.write_bytes(valid)
        self.assertEqual(journey.mac_png_digest(path), sha256_of(path))
        for image, reason in [(valid[:24], 'truncated PNG'), (valid[:-1], 'truncated PNG'),
                              (valid[:-1] + bytes([valid[-1] ^ 1]), 'bad PNG checksum'),
                              (valid + b'extra', 'invalid PNG end'), (png(rows=599), 'incomplete PNG raster'),
                              (png(rows=601), 'excess PNG data'), (png(mode=5), 'invalid PNG row filter'),
                              (png(height=100000), 'oversized PNG raster')]:
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                path.write_bytes(image)
                journey.mac_png_digest(path)

    @unittest.skipUnless(os.name == 'posix', 'Mac evidence uses absolute POSIX paths')
    def test_pending_review_is_never_an_editor_model(self):
        # Fake the GUI boundary only to check the evidence contract.
        def action(step, doc, arg):
            folder = doc.parent
            if step in ('open', 'reopen'):
                (folder / (step + '.pid')).write_text('100' if step == 'open' else '101')
            if step == 'close':
                (folder / (arg + '.status')).write_text('0')
            if step == 'save':
                doc.write_bytes(b'simulated save')
            if step in ('edit', 'read'):
                editing = step == 'edit'
                (folder / ('edited-window.txt' if editing else 'window.txt')).write_text('100 1' if editing else '101 2')
                image = png(81 if editing else 92)
                (folder / ('edited.png' if editing else 'reopened.png')).write_bytes(image)
            if step == 'export':
                (folder / 'export.pdf').write_bytes(b'simulated pdf')
                (folder / 'export.png').write_bytes(b'simulated render')

        app = Mock(source='upgrade', exe=Path(EXE))
        app.action.side_effect = action
        app.verify.return_value = self.packages['target']['binary_sha256']
        directory = self.root / 'journeys'
        with patch.object(journey, 'EDITORS', ('pptx',)), patch.object(journey, 'verify_document'), \
                patch.object(journey, 'verify_pdf'):
            journey.run_journeys(self.root, self.packages, app)
            report = journey.read(directory / 'results.json')
            self.assertEqual(report['visual_review'], 'pending')
            self.assertFalse((directory / 'pptx/state.txt').exists())
            for key, value, reason in [('state', 'invented', 'state claim'), ('visual_review', 'passed', 'state claim'),
                                       ('screenshot', 'stale', 'wrong screenshot')]:
                changed = copy.deepcopy(report)
                rows = changed['editors']['pptx']['stages']
                next(row for row in rows if row['step'] == 'read')[key] = value
                with self.assertRaisesRegex(ValueError, reason):
                    journey.audit(directory, changed, self.packages)
            edited = directory / 'pptx/edited.png'
            reopened = directory / 'pptx/reopened.png'
            for image, reason in [(edited.read_bytes()[:24], 'truncated PNG'),
                                  (reopened.read_bytes(), 'duplicate screenshot')]:
                edited.write_bytes(image)
                rows = report['editors']['pptx']['stages']
                next(row for row in rows if row['step'] == 'edit')['edit_capture'] = sha256_of(edited)
                with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                    journey.audit(directory, report, self.packages)

    @unittest.skipUnless(Path('/bin/bash').is_file(), 'needs bash')
    def test_window_diagnostics_are_bounded_and_keep_the_guard(self):
        script = self.root / 'journey.sh'
        shutil.copyfile(journey.HERE / 'mac/journey.sh', script)
        (self.root / 'lib.sh').write_text(r"""
app_pids() { echo 51; }
check_running_binary() { return 0; }
sleep() { :; }
window_lines() {
  case "$MODE-$stage" in
    initial-start) return 17 ;;
    title-start) printf 'AXStandardWindow\tprivate\n'; return ;;
    sheet-tip) printf 'AXStandardWindow\tslide.pptx\nAXSheet\tprivate\n'; return ;;
    empty-typed) return 0 ;;
  esac
  printf 'AXStandardWindow\tslide.pptx\n'
}
stage=start
close_feature_tip() { stage=tip; }
chord_statements() { echo typed; }
osascript() {
  if [[ $MODE = activate ]]; then return 1; fi
  if [[ $1 = -l ]]; then echo '100 200'; fi
  if [[ "$*" = *' Edit1234abcd'* ]]; then stage=typed; fi
}
""")
        for mode, label in [('activate', 'activate'), ('initial', 'initial ax=17'),
                            ('title', 'initial ax=0'), ('sheet', 'after-tip ax=0'),
                            ('empty', 'before-capture ax=0')]:
            with self.subTest(mode=mode), patch.dict(os.environ, MODE=mode):
                run = subprocess.run(['/bin/bash', script, 'edit', self.root / 'slide.pptx',
                                      '51', '1234abcd'], capture_output=True, timeout=5)
                self.assertEqual(run.returncode, 3)
                with patch('subprocess.run', return_value=run), self.assertRaises(journey.JourneyBlocked) as exc:
                    mac.gui('edit', self.root / 'slide.pptx', 51, '1234abcd')
                self.assertIn(label, str(exc.exception))
                self.assertNotIn('private', str(exc.exception))
                if mode == 'sheet':
                    self.assertIn('sheets=1', str(exc.exception))
                    self.assertIn('id=unknown', str(exc.exception))

    def test_untrusted_window_output_stays_out_of_the_report(self):
        message = b'initial ax=1 pid=51 windows=0 sheets=0 other=0 match=no id=55'
        for output in (message + b' private', message + b'\nprivate', b'\xff'):
            run = subprocess.CompletedProcess([], 3, stdout=output, stderr=b'private')
            with patch('subprocess.run', return_value=run), self.assertRaises(journey.JourneyBlocked) as exc:
                mac.gui('edit', self.root / 'slide.pptx', 51)
            self.assertEqual(str(exc.exception), 'edit: wrong editor window')


if __name__ == '__main__':
    unittest.main()
