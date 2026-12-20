"""Native Mac editor journeys on the installation left by a successful keep."""
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

from fetch_release import sha256_of
from journey import HERE, TAGS, JourneyBlocked, read, run_journeys
from journey_controls import on_ci, verify_replay
from journey_files import require
from mac.dmg import APP, check_bundle, check_host, check_signature
from release_identity import verify_package
from release_plan import validate


def native_arch():
    require(sys.platform == 'darwin', 'native macOS required')
    # uname alone can report x86_64 under Rosetta.
    translated = subprocess.check_output(['/usr/sbin/sysctl', '-in', 'sysctl.proc_translated'], timeout=10).strip()
    require(translated in (b'', b'0'), 'translated Mac process')
    machine = os.uname().machine
    require(machine in ('x86_64', 'arm64'), 'unsupported Mac architecture')
    return 'aarch64' if machine == 'arm64' else machine


def preflight(previous, target):
    arch = native_arch()
    check_host(arch, on_ci())
    for key, expected in dict(JOURNEYS='1', SYSTEM='macos', MODE='release', ARCH=arch,
                              PREVIOUS=TAGS['previous'], RELEASE=TAGS['target']).items():
        require(os.environ.get('HARNESS_' + key) == expected, 'wrong HARNESS_' + key)
    for key in ('HARNESS_MAC_APP', 'HARNESS_MAC_LOGDIR', 'PLISTBUDDY'):
        require(not os.environ.get(key), 'unexpected override ' + key)
    require(os.environ.get('HARNESS_MAC_CTRL', 'command') == 'command', 'expected Command shortcuts')
    manifest = json.loads(os.environ['HARNESS_MANIFEST'])
    validate('macos', TAGS, manifest)
    for role, path in [('previous', previous), ('target', target)]:
        verify_package(path, manifest[arch][role])
    for path in (previous, target):
        check_signature(path)
    for tool in ('pdftotext', 'pdffonts', 'pdftoppm', 'osascript', 'screencapture', 'hdiutil'):
        require(shutil.which(tool), 'missing ' + tool)


def verify_keep(root, previous, target):
    result = read(root / 'upgrade.json')
    require('official' not in result and 'coverage_errors' not in result, 'expected fresh keep')
    packages = {role: read(Path(os.environ['RUNNER_TEMP']) / f'official-{role}.json') for role in TAGS}
    verify_replay(result, packages, previous, target, system='macos', local=True)
    return packages


def gui(action, doc, pid, value=''):
    command = ['/bin/bash', HERE / 'mac/journey.sh', action, doc, str(pid), value]
    result = subprocess.run(command, capture_output=True, timeout=180 if action in ('ready', 'export') else 60)
    if result.returncode:
        reasons = {3: 'wrong editor window', 4: 'key dispatch failed', 5: 'document not ready',
                   6: 'capture unavailable', 7: 'missing Save dialog', 8: 'save panel rejected path',
                   9: 'wrong process', 10: 'click failed', 11: 'preexisting PDF'}
        reason = reasons.get(result.returncode, 'Mac automation failed')
        # No stderr, titles, file names or arbitrary output in the published report.
        if result.returncode in (3, 6) and isinstance(result.stdout, bytes):
            diagnostic = result.stdout.strip()
            if re.fullmatch(rb'(activate|(?:initial|after-tip|before-capture|after-capture) ax=[0-9]{1,3})'
                            rb' pid=[0-9]{1,10}(?: windows=[0-9]{1,4} sheets=[0-9]{1,4} other=[0-9]{1,4}'
                            rb' match=(?:yes|no) id=(?:unknown|[0-9]{1,10}))?',
                            diagnostic):
                reason += ' (' + diagnostic.decode('ascii') + ')'
        raise JourneyBlocked(action + ': ' + reason)


def wait_written(path, before, seconds):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if path.is_file() and path.stat().st_size:
            digest = sha256_of(path)
            if digest != before:
                time.sleep(2)
                if path.is_file() and sha256_of(path) == digest:
                    return
        time.sleep(.5)
    raise JourneyBlocked('save-not-written' if before else 'export-not-written')


class Mac:
    source = 'upgrade'

    def __init__(self, target):
        self.target = target
        self.exe = check_bundle(Path(APP), target)
        self.process = None

    def verify(self, pid, doc):
        proc = self.process
        require(proc and proc.pid == pid and proc.poll() is None, 'wrong editor process')
        require(proc.args == [str(self.exe), str(doc)], 'wrong editor command line')
        actual = subprocess.check_output(['/bin/ps', '-ww', '-p', str(pid), '-o', 'comm='], timeout=10)
        require(os.fsdecode(actual).strip() == str(self.exe), 'wrong process executable')
        digest = sha256_of(self.exe)
        require(digest == self.target['binary_sha256'] and proc.poll() is None, 'wrong running binary')
        return digest

    def action(self, action, doc, argument):
        if action in ('open', 'reopen'):
            require(self.process is None, 'previous process still owned')
            require(check_bundle(Path(APP), self.target) == self.exe, 'installation changed')
            gui('free', doc, 0)
            self.launch, self.doc = action, doc
            # Retain the actual application child and its wait status, never the exit of open(1).
            self.process = subprocess.Popen([str(self.exe), str(doc)], stdin=subprocess.DEVNULL,
                                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            (doc.parent / (action + '.pid')).write_text(str(self.process.pid))
        proc = self.process
        self.verify(proc.pid, doc)
        if action in ('open', 'reopen'):
            gui('ready', doc, proc.pid)
        elif action == 'close':
            require(argument == self.launch, 'wrong close session')
            gui('close', doc, proc.pid)
            status = proc.wait(timeout=25)
            (doc.parent / (argument + '.status')).write_text(str(status))
            self.process = None
            return
        else:
            gui(action, doc, proc.pid, argument if action == 'edit' else '')
            if action == 'save':
                wait_written(doc, argument, 30)
            if action == 'export':
                wait_written(doc.parent / 'export.pdf', None, 120)
        self.verify(proc.pid, doc)

    def cleanup(self):
        proc = self.process
        if proc is None:
            return {}
        outcome = {'close': 'already exited', 'exit': None}
        try:
            if proc.poll() is None:
                try:
                    gui('close', self.doc, proc.pid)
                    proc.wait(timeout=8)
                    outcome['close'] = 'requested'
                except (JourneyBlocked, OSError, subprocess.SubprocessError):
                    if proc.poll() is None:
                        proc.kill()
                        outcome['close'] = 'forced'
            outcome['exit'] = proc.wait(timeout=5)
            self.process = None
            (self.doc.parent / (self.launch + '.status')).write_text(str(outcome['exit']))
        except (OSError, subprocess.SubprocessError) as error:
            outcome['error'] = type(error).__name__
        return outcome


def main(destination, previous, target):
    preflight(previous, target)
    if destination != '--preflight':
        root = Path(destination).resolve()
        packages = verify_keep(root, previous, target)
        run_journeys(root, packages, Mac(packages['target']))


if __name__ == '__main__':
    if len(sys.argv) != 4:
        sys.exit('usage: journey_macos.py --preflight|KEEP_DIR PREVIOUS_DMG TARGET_DMG')
    try:
        main(sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3]))
    except (ValueError, KeyError, OSError, subprocess.SubprocessError, JourneyBlocked) as error:
        sys.exit('[journeys] ' + str(error))
