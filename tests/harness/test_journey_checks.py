"""Regression checks independent of the desktop or the installed packages."""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from fetch_release import sha256_of
from journey import HERE, binary_digest, check_lines, exit_status, screenshot_digest, verify_state


class PilotChecks(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.folder = Path(work.name)

    def test_hidden_result(self):
        # The text layer and the two neighboring cells survive a white rectangle over B1.
        cells = [[(0, 0, 8, 2), (16, 0, 24, 2), (32, 0, 40, 2)]]
        bitmap = b'P4\n40 2\n' + bytes([255, 0, 255, 0, 255]) * 2
        check_lines(bitmap, cells, 40, 2)
        hidden = b'P4\n40 2\n' + bytes([255, 0, 0, 0, 255]) * 2
        with self.assertRaisesRegex(ValueError, 'missing visible PDF word'):
            check_lines(hidden, cells, 40, 2)

    def test_paragraphs_with_overlapping_font_extents(self):
        lines = [[(0, 0, 8, 3)], [(0, 1, 8, 4)]]
        header = b'P4\n8 4\n'
        check_lines(header + bytes([255, 0, 0, 255]), lines, 8, 4)
        with self.assertRaisesRegex(ValueError, 'overlapping'):
            check_lines(header + bytes([255] * 4), lines, 8, 4)

    def test_live_cells(self):
        token = 'c7942a17'
        good = '47\nA1*3+7\n148\nRef' + token
        verify_state('xlsx', token, good)
        for state in (good.replace('148', '43'), good.replace('A1*3+7', 'constant'), '47', ''):
            with self.assertRaisesRegex(ValueError, 'wrong editor state'):
                verify_state('xlsx', token, state)

    def test_window_owner(self):
        (self.folder / 'window.txt').write_text('86 7000')
        with self.assertRaisesRegex(ValueError, 'wrong window owner'):
            screenshot_digest(self.folder, 87)
        (self.folder / 'reopened.png').write_bytes(b'nonempty')
        with self.assertRaisesRegex(ValueError, 'not a PNG'):
            screenshot_digest(self.folder, 86)

    @unittest.skipUnless(sys.platform == 'linux', 'Linux procfs')
    def test_running_binary(self):
        binary_digest(os.getpid(), {'binary_sha256': sha256_of(sys.executable)})
        with self.assertRaisesRegex(ValueError, 'wrong running binary'):
            binary_digest(os.getpid(), {'binary_sha256': '0' * 64})

    @unittest.skipUnless(sys.platform == 'linux', 'Linux session bus')
    def test_termination_is_not_a_clean_close(self):
        command = ['bash', HERE / 'journey.sh', 'supervise', self.folder / 'open.status',
                   'dbus-run-session', '--', 'bash', '-c']
        subprocess.run(command + ['exit 0'], check=True)
        self.assertEqual(exit_status(self.folder, 'open'), 0)
        result = subprocess.run(command + ['kill -TERM $$'])
        self.assertNotEqual(result.returncode, 0)
        with self.assertRaisesRegex(ValueError, 'abnormal process exit'):
            exit_status(self.folder, 'open')


if __name__ == '__main__':
    unittest.main()
