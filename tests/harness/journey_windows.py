"""Windows NSIS journeys after keep. --local only replays a qualified keep on a test PC."""
import argparse
import ctypes
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path, PureWindowsPath

from fetch_release import sha256_of
from journey import HERE, TAGS, JourneyBlocked, read, run_journeys, verify_state
from journey_controls import on_ci, verify_replay
from journey_files import require
from release_identity import nsis_binary_sha256, verify_binary, verify_package
from release_plan import validate

PS_REASONS = frozenset("""
    cdp-required wrong-cdp-owner wrong-page-count cdp-connection-failed unexpected-window
    window-changed app-unavailable browser-still-running cdp-port-busy editor-exited
    no-editor-window document-not-ready missing-instance-log edit-blocked save-failed
    saved-unchanged probe-unavailable capture-failed export-existing not-in-foreground
    export-no-dialog export-not-written invalid-cdp-target cdp-target-changed
    wrong-dialog-owner dialog-submit-failed dialog-still-open unexpected-save-dialog
""".split())


def native_x64():
    if sys.platform != 'win32':
        return False
    process, host = ctypes.c_ushort(), ctypes.c_ushort()
    kernel = ctypes.WinDLL('kernel32')
    ok = kernel.IsWow64Process2(ctypes.c_void_p(-1), ctypes.byref(process), ctypes.byref(host))
    return bool(ok and process.value == 0 and host.value == 0x8664)


def preflight(previous, target, local=False):
    if local:
        require(not on_ci(), 'local validation forbidden on CI')
    require(native_x64() and os.environ.get('RUNNER_ARCH', 'X64') == 'X64'
            and os.environ.get('HARNESS_SYSTEM', 'windows') == 'windows', 'native Windows x64 required')
    for key, value in dict(JOURNEYS='1', MODE='release', ARCH='x86_64', PAGE_INPUT='cdp',
                           RELEASE=TAGS['target'], PREVIOUS=TAGS['previous']).items():
        require(os.environ.get('HARNESS_' + key) == value, 'wrong HARNESS_' + key)
    require(not os.environ.get('HARNESS_PACKAGE') and not os.environ.get('HARNESS_APP_EXE'),
            'expected the registered NSIS installation')
    manifest = json.loads(os.environ['HARNESS_MANIFEST'])
    validate('windows', TAGS, manifest)
    selected = manifest['x86_64']
    verify_package(previous, selected['previous'])
    verify_package(target, selected['target'])
    for tool in ('powershell.exe', '7z', 'pdftotext', 'pdftoppm', 'pdffonts'):
        require(shutil.which(tool), f'missing {tool}')
    return selected


def verify_keep(root, previous, target, selected, local):
    result = read(root / 'upgrade.json')
    require(result['from_id'] == result['to_id'] == 'org.euro-office.lite', 'wrong application ID')
    if local:
        packages = result['official']
    else:
        # Qualification adds official/coverage_errors only after all four rounds.
        require('official' not in result and 'coverage_errors' not in result, 'expected fresh keep')
        packages = {role: read(Path(os.environ['RUNNER_TEMP']) / f'official-{role}.json') for role in TAGS}
    verify_replay(result, packages, previous, target, local=not local, system='windows')
    for role, path in [('previous', previous), ('target', target)]:
        data = packages[role]
        require(all(data.get(k) == v for k, v in selected[role].items()), 'manifest mismatch')
        exe = PureWindowsPath(data['path'])
        require(exe.is_absolute() and exe.name.lower() == 'euro-office-lite.exe'
                and data['version'] == TAGS[role][1:], 'wrong installed identity')
        require(nsis_binary_sha256(path) == data['binary_sha256'], 'wrong NSIS executable')
    require(packages['previous']['binary_sha256'] != packages['target']['binary_sha256'], 'unchanged binary')
    return packages


def powershell(operation, doc=None, pid=None, value=None, binding=None):
    command = ['powershell.exe', '-NoProfile', '-NonInteractive', '-WindowStyle', 'Hidden',
               '-ExecutionPolicy', 'Bypass', '-File', HERE / 'win/journey.ps1', '-Operation', operation]
    if doc is not None:
        command += ['-Document', doc, '-AppPid', str(pid)]
    if value is not None:
        command += ['-Value', value]
    if binding is not None:
        command += ['-PageBinding', binding]
    timeout = {'open': 230, 'reopen': 230, 'export': 230, 'info': 45, 'close': 30}.get(operation, 100)
    try:
        result = subprocess.run(command, capture_output=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        raise JourneyBlocked(f'{operation} timed out after {timeout}s') from None
    # Only controlled status codes and validated editor state belong in evidence.
    if result.returncode:
        if result.returncode == 2:
            raise JourneyBlocked('running executable verification failed')
        if result.returncode == 3:
            reason = result.stdout.decode('utf-8-sig', errors='replace').strip()
            if reason in PS_REASONS:
                raise JourneyBlocked(reason)
        if operation == 'save' and result.returncode in (4, 5):
            reason = {4: 'save-key-failed', 5: 'save-not-written'}[result.returncode]
            raise JourneyBlocked(reason)
        raise JourneyBlocked(f'{operation} blocked (PowerShell exit {result.returncode})')
    return result.stdout


def installed(target):
    info = json.loads(powershell('info').decode('utf-8-sig'))
    exe = Path(info['exe'])
    require(exe.is_absolute() and exe.name.lower() == 'euro-office-lite.exe', 'wrong executable path')
    verify_binary(exe, 'windows', 'x86_64', info['version'], target, target['binary_sha256'])
    return exe, info['arguments']


class Windows:
    def __init__(self, target, local):
        self.target = target
        self.source = 'local-validation' if local else 'upgrade'
        self.exe, _ = installed(target)
        if not local:
            require(str(self.exe) == target['path'], 'wrong installed executable')
        self.process = None

    def verify(self, pid, doc):
        proc = self.process
        require(proc and proc.pid == pid and proc.poll() is None, 'wrong editor process')
        require(proc.args == [str(self.exe), str(doc)], 'wrong editor command line')
        digest = sha256_of(self.exe)
        require(digest == self.target['binary_sha256'], 'wrong running binary')
        return digest

    def action(self, action, doc, argument):
        if action in ('open', 'reopen'):
            require(self.process is None, 'previous process still owned')
            exe, arguments = installed(self.target)
            require(exe == self.exe, 'installation changed')
            env = dict(os.environ, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=arguments)
            self.launch, self.doc = action, doc
            self.process = subprocess.Popen([str(exe), str(doc)], env=env, cwd=doc.parent,
                                            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                            stderr=subprocess.DEVNULL)
            (doc.parent / (action + '.pid')).write_text(str(self.process.pid))
        proc = self.process
        self.verify(proc.pid, doc)
        if action in ('open', 'reopen'):
            binding = powershell(action, doc, proc.pid).strip()
            if not re.fullmatch(b'[A-F0-9]{64}', binding):
                raise JourneyBlocked('invalid page binding')
            self.binding = binding.decode('ascii')
            return
        if action == 'close':
            require(argument == self.launch, 'wrong close session')
            powershell('close', doc, proc.pid)
            status = proc.wait(timeout=25)
            (doc.parent / (argument + '.status')).write_text(str(status))
            self.process = None
            return
        if action == 'title':
            return powershell('probe', doc, proc.pid, binding=self.binding).removeprefix(b'\xef\xbb\xbf')
        value = argument if action in ('edit', 'save') else None
        return powershell(action, doc, proc.pid, value, binding=self.binding)

    def read_state(self, doc, kind, token):
        self.verify(self.process.pid, doc)
        raw = powershell('probe', doc, self.process.pid, binding=self.binding)
        try:
            state = '\n'.join(raw.decode('utf-8-sig').splitlines()) + '\n'
        except UnicodeError:
            raise JourneyBlocked('invalid editor probe encoding') from None
        if not state.strip() or state.startswith('PROBE-ERROR'):
            raise JourneyBlocked('editor probe unavailable')
        try:
            verify_state(kind, token, state)
        except ValueError:
            raise ValueError('wrong editor state') from None
        (doc.parent / 'state.txt').write_text(state)
        return state

    def cleanup(self):
        proc = self.process
        if proc is None:
            return {}
        outcome = {'close': 'already exited', 'exit': None}
        try:
            if proc.poll() is None:
                try:
                    powershell('close', self.doc, proc.pid)
                    proc.wait(timeout=8)
                    outcome['close'] = 'requested'
                except (OSError, subprocess.SubprocessError, JourneyBlocked):
                    if proc.poll() is None:
                        proc.kill()  # The retained Popen handle, never a PID lookup.
                        outcome['close'] = 'forced'
            outcome['exit'] = proc.wait(timeout=5)
            self.process = None
            (self.doc.parent / (self.launch + '.status')).write_text(str(outcome['exit']))
        except (OSError, subprocess.SubprocessError) as error:
            outcome['error'] = type(error).__name__
        return outcome


def main():
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--preflight', action='store_true')
    mode.add_argument('--local', action='store_true')
    parser.add_argument('root', type=Path, nargs='?')
    parser.add_argument('previous', type=Path)
    parser.add_argument('target', type=Path)
    args = parser.parse_args()
    if args.preflight != (args.root is None):
        parser.error('provide KEEP_DIR only for the journey run')
    selected = preflight(args.previous, args.target, args.local)
    if not args.preflight:
        root = args.root.resolve()
        packages = verify_keep(root, args.previous, args.target, selected, args.local)
        run_journeys(root, packages, Windows(packages['target'], args.local))


if __name__ == '__main__':
    try:
        main()
    except (ValueError, KeyError, OSError, subprocess.SubprocessError, JourneyBlocked) as error:
        sys.exit('[journeys] ' + str(error))
