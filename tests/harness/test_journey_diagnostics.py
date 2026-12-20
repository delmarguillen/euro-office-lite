"""Exercise PPTX failures without an editor, display or inspector."""
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import evaluate
import journey

TITLE = b'15\n15\nTitle Edit1234abcd\n'


@unittest.skipUnless(sys.platform == 'linux', 'Linux procfs')
class TitleDiagnostics(unittest.TestCase):
    def simulate(self, answer, close_code=0, save_code=5, reopened=None):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        root = Path(work.name)
        folder = root / 'journeys' / 'pptx'
        self.state = folder / 'state.txt'
        self.actions = []

        def action(command, **kwargs):
            name = command[2]
            self.actions.append(name)
            if name == 'open':
                (folder / 'open.pid').write_text(str(os.getpid()) if save_code else '99999999')
            elif name == 'reopen':
                (folder / 'reopen.pid').write_text(str(os.getpid()))
            elif name == 'title':
                self.assertEqual(command[-1], '')
                self.assertEqual(kwargs['stdout'], subprocess.PIPE)
                self.assertEqual(kwargs['stderr'], subprocess.DEVNULL)
                response = reopened if 'reopen' in self.actions else answer
                if response is None:
                    raise subprocess.CalledProcessError(2, command)
                return subprocess.CompletedProcess(command, 0, stdout=response)
            elif name == 'save':
                if save_code:
                    raise subprocess.CalledProcessError(save_code, command)
                command[3].write_bytes(b'simulated save')
            elif name == 'read':
                # Stop after the validated state, before any screenshot or PDF check.
                self.assertEqual(self.state.read_bytes(), TITLE)
                raise subprocess.CalledProcessError(2, command)
            elif name == 'close':
                if close_code == 3:
                    (folder / 'open.status').write_text('143')
                if close_code:
                    raise subprocess.CalledProcessError(close_code, command)
                (folder / (command[-1] + '.status')).write_text('0')
            else:
                self.assertEqual(name, 'edit')
            return subprocess.CompletedProcess(command, 0)

        with patch.object(journey, 'EDITORS', ('pptx',)), patch.dict(os.environ, HARNESS_PILOT_SHA='test'), \
                patch.object(journey, 'verify_keep', return_value={'target': {}}), \
                patch.object(journey, 'verify_document', wraps=journey.verify_document if save_code else None), \
                patch.object(journey, 'process_matches'), patch.object(journey, 'binary_digest', return_value='a'), \
                patch('secrets.token_hex', return_value='1234abcd'), patch('subprocess.run', side_effect=action):
            with self.assertRaisesRegex(ValueError, 'incomplete pptx journey'):
                journey.main(root)
        report = root / 'journeys' / 'results.json'
        self.assertNotIn('private', report.read_text() + (folder / 'actions.log').read_text())
        self.assertEqual(journey.read(report)['format_version'], 2)
        rows = journey.read(report)['editors']['pptx']['stages']
        return {row['step']: row for row in rows}

    def test_missing_edit_blocks_save_even_if_cleanup_fails(self):
        steps = self.simulate(b'15\n15\nTitle\n', close_code=2)
        self.assertEqual(self.actions, ['open', 'edit', 'title', 'close'])
        edit = steps['edit']
        self.assertEqual(edit['pre_save']['title'], 'Title')
        self.assertEqual(edit['outcome'], 'blocked')
        self.assertEqual(edit['error'], 'title edit not observed')
        self.assertEqual(edit['cleanup'], {'close': 'failed', 'exit': None})
        self.assertEqual(steps['save']['outcome'], 'not-run')

    def test_wrong_placeholder_blocks_save(self):
        steps = self.simulate(b'1\n15\nTitle Edit1234abcd\n')
        self.assertNotIn('save', self.actions)
        self.assertEqual(steps['edit']['outcome'], 'blocked')
        self.assertIn('wrong title placeholder', steps['edit']['error'])
        self.assertEqual(steps['edit']['pre_save']['placeholder'], '1')

    def test_unexpected_text_is_not_logged(self):
        steps = self.simulate(b'15\n15\nprivate\n')
        self.assertNotIn('save', self.actions)
        self.assertEqual(steps['edit']['pre_save']['title'], 'other')
        self.assertEqual(steps['edit']['pre_save']['length'], 7)

    def test_probe_errors_are_not_missing_edits(self):
        for answer in (None, b'PROBE-ERROR private', b'', b'invalid\ninvalid\nTitle Edit1234abcd'):
            with self.subTest(answer=answer):
                steps = self.simulate(answer)
                self.assertEqual(self.actions, ['open', 'edit', 'title', 'close'])
                self.assertEqual(steps['edit']['outcome'], 'blocked')
                self.assertIn('title probe', steps['edit']['error'])
                self.assertEqual(steps['save']['outcome'], 'not-run')

    def test_unchanged_save_and_forced_close_are_distinct(self):
        steps = self.simulate(b'15\n15\nTitle Edit1234abcd\n', close_code=3)
        self.assertEqual(self.actions, ['open', 'edit', 'title', 'save', 'close'])
        self.assertEqual(steps['edit']['outcome'], 'passed')
        self.assertEqual(steps['edit']['pre_save']['title'], 'Title Edit1234abcd')
        save = steps['save']
        self.assertEqual(save['outcome'], 'blocked')
        self.assertEqual(save['error'], 'save-not-written')
        self.assertFalse(save['changed'])
        self.assertEqual(save['sha256'], steps['input']['sha256'])
        self.assertEqual(save['cleanup'], {'close': 'forced', 'exit': 143})
        self.assertEqual(steps['close']['outcome'], 'not-run')

    def test_save_key_failure_does_not_retry(self):
        steps = self.simulate(TITLE, save_code=4)
        self.assertEqual(self.actions.count('save'), 1)
        self.assertEqual(steps['save']['error'], 'save-key-failed')
        self.assertEqual(steps['save']['outcome'], 'blocked')

    def test_save_key_strict_mode_is_opt_in(self):
        script = """
        . "$1"
        shift
        send_keys_to() { echo "$2"; return 1; }
        wait_for() { echo waited; return 1; }
        save_document 123 ignored ignored /dev/null "$@" && exit 1
        echo "$OBSERVED"
        """
        for mode, expected in [(['strict'], ['ctrl+s', 'save-key-failed']),
                               ([], ['ctrl+s', 'waited', 'save-not-written'])]:
            command = ['bash', '-c', script, 'test', journey.HERE / 'run.sh', *mode]
            self.assertEqual(subprocess.check_output(command, text=True).splitlines(), expected)

    def test_reopened_probe_error_or_wrong_text_never_reaches_disk(self):
        for response in (None, b'PROBE-ERROR private', b'15\n15\nprivate\n'):
            with self.subTest(response=response):
                steps = self.simulate(TITLE, save_code=0, reopened=response)
                self.assertFalse(self.state.exists())
                self.assertNotIn('read', self.actions)
                self.assertNotEqual(steps['read']['outcome'], 'passed')

    def test_valid_reopened_title_is_recorded_before_screenshot(self):
        self.simulate(TITLE, save_code=0, reopened=TITLE)
        self.assertIn('read', self.actions)
        self.assertEqual(self.state.read_bytes(), TITLE)

    def test_audit_requires_matching_pre_save_evidence_except_for_legacy_reports(self):
        steps = {'read': {'state': TITLE.decode()}, 'edit': {'expected': 'edit submitted in the app'}}
        current = {'format_version': 2}
        token = '1234abcd'
        journey.audit_title({}, steps, token)
        for edit in ({'expected': 'edited title observed in the app before save'}, {}):
            with self.subTest(edit=edit), self.assertRaisesRegex(ValueError, 'pre-save'):
                journey.audit_title({}, dict(steps, edit=edit), token)
        with self.assertRaisesRegex(ValueError, 'pre-save'):
            journey.audit_title(current, steps, token)
        good = dict(placeholder='15', title_type='15', length=18, title='Title Edit' + token)
        steps['edit']['pre_save'] = good
        journey.audit_title(current, steps, token)
        with self.assertRaisesRegex(ValueError, 'version'):
            journey.audit_title({'format_version': 3}, steps, token)
        for field, value in [('title', 'Title Editdeadbeef'), ('length', 17),
                             ('placeholder', '1'), ('title_type', '1')]:
            steps['edit']['pre_save'] = dict(good, **{field: value})
            for report in (current, {}):
                with self.subTest(field=field, report=report), self.assertRaisesRegex(ValueError, 'pre-save'):
                    journey.audit_title(report, steps, token)

    @unittest.skipUnless(shutil.which('node'), 'needs Node')
    def test_text_box_requires_a_single_exact_paragraph(self):
        script = r"""
        const assert = require("assert");
        const win = {document: {hasFocus: () => true}, addEventListener() {}};
        const suffix = " Harness75pptx";
        const expected = "Harness slide text" + suffix;
        function check(paragraphs) {
          const Content = paragraphs.map(text => ({GetText: () => text}));
          const shape = {getDocContent: () => ({Content})};
          const slides = [{cSld: {spTree: [shape]}}];
          return probe(["before", suffix], {}, win, () => slides);
        }
        assert.strictEqual(check([expected]), "complete focused armed");
        assert.strictEqual(check([expected + "\r\n"]), "complete focused armed");
        for (const wrong of [["Harness slide", "text" + suffix], [expected, ""],
                             [expected + "\r\n\r\n"], [expected + " \r\n"],
                             [" " + expected], [expected + " "], [expected + "\t"]]) {
          assert.strictEqual(check(wrong), "other focused armed");
        }
        """
        probe = (journey.HERE / 'probes/pptx-save.js').read_text()
        subprocess.run(['node'], input='const probe = (' + probe + ');\n' + script,
                       text=True, timeout=10, check=True)

    def test_deadline_is_distinct_from_a_killed_inspector(self):
        with tempfile.TemporaryDirectory() as folder:
            child = Path(folder) / 'worker.py'
            child.write_text('import os, signal, sys, time\n'
                             'signal.signal(signal.SIGTERM, signal.SIG_IGN)\n'
                             'if sys.argv[1] == "kill": os.kill(os.getpid(), signal.SIGKILL)\n'
                             'time.sleep(20)\n')
            with patch.object(evaluate, '__file__', str(child)):
                self.assertEqual(evaluate.bounded(['kill'], seconds=5), 1)
                self.assertEqual(evaluate.bounded(['stall'], seconds=0.5), 124)

    def test_cancellation_during_deadline_check_takes_priority(self):
        with tempfile.TemporaryDirectory() as folder:
            child = Path(folder) / 'worker.py'
            child.write_text('import time; time.sleep(5)\n')
            previous = signal.getsignal(signal.SIGTERM)
            ticks = iter([0.0, 8.0])

            def cancel_at_deadline():
                now = next(ticks)
                if now == 8.0:
                    signal.raise_signal(signal.SIGTERM)
                return now

            with patch.object(evaluate, '__file__', str(child)), patch.object(evaluate, 'time') as clock:
                clock.monotonic.side_effect = [0.0, 8.0]
                self.assertEqual(evaluate.bounded([]), 124)
                clock.monotonic.side_effect = cancel_at_deadline
                self.assertEqual(evaluate.bounded([]), 1)
            self.assertEqual(signal.getsignal(signal.SIGTERM), previous)

    def test_cancelled_supervisor_reaps_a_stalled_inspector(self):
        with tempfile.TemporaryDirectory() as folder:
            inspector = Path(folder) / 'inspector.py'
            ready = Path(folder) / 'ready'
            inspector.write_text('import os, signal, time\n'
                                 'from pathlib import Path\n'
                                 'signal.signal(signal.SIGTERM, signal.SIG_IGN)\n'
                                 'Path(__file__).with_name("ready").write_text(str(os.getpid()))\n'
                                 'time.sleep(4)\n')
            command = [sys.executable, '-I', evaluate.__file__, '--bounded', str(inspector),
                       '1', '/dev/null']
            with subprocess.Popen(command, stdout=subprocess.PIPE) as supervisor:
                for _ in range(200):
                    if ready.exists() and ready.read_text():
                        break
                    time.sleep(0.01)
                pid = int(ready.read_text())
                supervisor.terminate()
                output, _ = supervisor.communicate(timeout=2)
                self.assertEqual((supervisor.returncode, output), (1, b''))
                self.assertFalse(Path(f'/proc/{pid}').exists())

    def test_functional_pptx_does_not_save_an_unverified_edit(self):
        script = r"""
        . "$1/run.sh"
        read_case "$1/cases/pptx-edit-save.toml"
        sleep() { :; }
        focus_document() { :; }
        send_keys() { :; }
        send_text() { typed=yes; [[ $mode != typing ]]; }
        main_window() { if [[ $typed = yes ]]; then echo 73; else echo 42; fi; }
        x() {
          case $2 in
            getactivewindow)
              if [[ $mode = focus || $mode = switch && $typed = yes ]]; then echo 73; else echo 42; fi ;;
            getwindowpid)
              if [[ $mode = owner && $typed = yes ]]; then echo 777; else echo 123; fi ;;
            -k)
              [[ "$*" == "timeout -k 1 3 python3 -I $HERE/pptx_save_key.py 123 42" ]] || exit 91
              [[ $mode != late ]] || return 3
              echo dispatch
              [[ $mode != key ]] ;;
            *) exit 92 ;;
          esac
        }
        pptx_probe() {
          case "$mode-$1" in
            partial-before) echo 'partial focused armed' ;;
            timeout-before) return 124 ;;
            bad-before) echo 'PROBE-ERROR private' ;;
            blurred-before) echo 'complete blurred armed' ;;
            *-before) echo 'complete focused armed' ;;
            *-after) echo 'complete focused seen' ;;
          esac
        }
        send_keys_to() { exit 93; }
        wait_for() { echo waited; [[ $mode = saved ]]; }
        file_changed() { [[ $mode = saved ]]; }
        sha256_of() { echo changed; }
        check_saved() { echo checked; OBSERVED=saved-as-expected; }
        mode=$2
        observe_open_document 123 slide.pptx original before /dev/null pptx-edit-save
        echo "$OBSERVED $DETAIL"
        """
        for mode, outcome in [('partial', 'edit-incomplete'), ('timeout', 'edit-probe-timeout'),
                              ('bad', 'edit-probe-unavailable'), ('typing', 'edit-key-failed'),
                              ('focus', 'edit-focus-lost'), ('blurred', 'edit-focus-lost'),
                              ('switch', 'save-focus-lost'), ('owner', 'save-focus-lost'),
                              ('late', 'save-focus-lost'),
                              ('key', 'save-key-failed'), ('missing', 'save-not-written'),
                              ('saved', 'saved-as-expected')]:
            with self.subTest(mode=mode):
                command = ['bash', '-c', script, 'test', journey.HERE, mode]
                out = subprocess.check_output(command, text=True, timeout=5)
                self.assertIn(outcome, out)
                self.assertNotIn('private', out)
                self.assertEqual('dispatch\n' in out, mode in ('key', 'missing', 'saved'))
                self.assertEqual('waited\n' in out, mode in ('missing', 'saved'))
                self.assertEqual('checked\n' in out, mode == 'saved')
                if mode == 'missing':
                    self.assertIn('after=complete focused seen', out)
                    self.assertIn('hash=unchanged', out)


if __name__ == '__main__':
    unittest.main()
