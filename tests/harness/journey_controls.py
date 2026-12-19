"""Replay a successful keep report and exercise negative controls on isolated copies."""
import copy
import json
import os
import shutil
import sys
import tempfile
from pathlib import Path, PureWindowsPath

from journey import EDITORS, TAGS, audit, read, verify_document, verify_pdf, verify_state
from journey_files import require
from release_identity import nsis_binary_sha256, verify_package
from release_plan import filename, validate
from release_results import validate_round


def reject(label, expected, check, *args):
    try:
        check(*args)
    except (OSError, ValueError) as error:
        if expected not in str(error):
            raise
        print(f'OK {label}: {expected}')
        return
    raise ValueError(f'negative control unexpectedly passed: {label}')


def on_ci():
    return any(k in os.environ for k in ('CI', 'GITHUB_ACTIONS', 'GITHUB_RUN_ID', 'GITHUB_SHA', 'GITHUB_RUN_ATTEMPT'))


def verify_windows_arch(arch):
    runner = {'x86_64': 'X64', 'aarch64': 'ARM64'}.get(arch)
    require(runner and os.environ.get('HARNESS_SYSTEM', 'windows') == 'windows', 'unsupported Windows host')
    # Archived evidence may be replayed offline without a runner or an installed app.
    for key, expected in [('HARNESS_ARCH', arch), ('RUNNER_ARCH', runner)]:
        if on_ci() or key in os.environ:
            require(os.environ.get(key) == expected, 'wrong ' + key)


def verify_replay(result, packages, previous, target, *, local=False, system='linux'):
    validate_round('keep', result)
    # An archived local run can be replayed on another machine without an installed app.
    arch = os.environ.get('HARNESS_ARCH', packages['target']['arch'])
    require(arch in ('x86_64', 'aarch64'), 'unsupported replay architecture')
    require(system in ('linux', 'windows', 'macos'), 'wrong replay system')
    if system in ('windows', 'macos'):
        if system == 'macos':
            from mac.dmg import IDENTIFIER, check_host, check_image
            check_host(arch, on_ci())
            require(result['from_id'] == result['to_id'] == IDENTIFIER, 'wrong Mac app identity')
        else:
            verify_windows_arch(arch)
        require(packages['previous']['binary_sha256'] != packages['target']['binary_sha256'], 'unchanged binary')
        if on_ci():
            label = 'Windows' if system == 'windows' else 'Mac'
            require(os.environ.get('HARNESS_MANIFEST'), f'missing {label} manifest')
        if 'HARNESS_MANIFEST' in os.environ:
            manifest = json.loads(os.environ['HARNESS_MANIFEST'])
            validate(system, TAGS, manifest)
            for role, selected in manifest[arch].items():
                require(all(packages[role].get(k) == v for k, v in selected.items()), 'manifest mismatch')
    for role, key, path in [('previous', 'from', previous), ('target', 'to', target)]:
        entry = packages[role]
        require(entry['system'] == system and entry['arch'] == arch, 'wrong replay architecture')
        require(entry['role'] == role and entry['tag'] == TAGS[role], 'unexpected release')
        if system == 'windows':
            exe = PureWindowsPath(entry['path'])
            require(exe.is_absolute() and exe.name.lower() == 'euro-office-lite.exe'
                    and entry['version'] == TAGS[role][1:], 'wrong installed identity')
        require(result[key] == entry['name'] == filename(system, arch, TAGS[role]), 'wrong keep package')
        require(result[key + '_binary_sha256'] == entry['binary_sha256'], 'wrong keep binary')
        verify_package(path, entry)
    if not local or 'official' in result or 'coverage_errors' in result:
        require(result.get('official') == packages, 'wrong official packages')
        require(result.get('coverage_errors') == [], 'incomplete official coverage')
    if system == 'windows':
        # Matching reports alone do not prove that either PE came from the pinned NSIS.
        for role, path in [('previous', previous), ('target', target)]:
            require(nsis_binary_sha256(path, arch) == packages[role]['binary_sha256'], 'wrong NSIS executable')
    if system == 'macos':
        for role, path in [('previous', previous), ('target', target)]:
            check_image(path, packages[role])


def verify_origin(report):
    system = report['packages']['target']['system']
    local = report.get('run') == 'local'
    require(os.environ.get('HARNESS_SYSTEM', system) == system, 'wrong replay system')
    if system in ('windows', 'macos'):
        if system == 'windows' and report['source'] == 'local-validation':
            require(local and not on_ci(), 'local validation only')
            local = False  # Local validation takes a previously qualified keep.
        else:
            require(report['source'] == 'upgrade', 'unknown upgrade source')
            if on_ci():
                for key, variable in [('run', 'GITHUB_RUN_ID'), ('sha', 'GITHUB_SHA'), ('attempt', 'GITHUB_RUN_ATTEMPT')]:
                    require(os.environ.get(variable) and report.get(key) == os.environ[variable],
                            'wrong Actions ' + key)
    return local


def controls(root, previous, target, scratch):
    directory = root / 'journeys'
    report = read(directory / 'results.json')
    packages = report['packages']
    local = verify_origin(report)
    verify_replay(read(root / 'upgrade.json'), packages, previous, target,
                  local=local, system=packages['target']['system'])
    audit(directory, report, packages)
    if os.environ.get('HARNESS_F1') == '1':
        from font_journey import replay
        replay(root / 'f1', packages, scratch, reject)
    reject('previous as target', 'unexpected package name', verify_package, previous, packages['target'])
    for i, kind in enumerate(EDITORS):
        folder = directory / kind
        item = report['editors'][kind]
        token = item['token']
        # Keep the input, artifacts and the report read-only during negative controls.
        reason = {'docx': 'expected paragraph', 'xlsx': 'expected 47', 'pptx': 'expected title'}[kind]
        reject(kind + ' lost edit', reason, verify_document, folder / ('original.' + kind), token, True)
        if packages['target']['system'] == 'macos':
            altered = copy.deepcopy(report)
            other_kind = EDITORS[(i + 1) % len(EDITORS)]
            def capture(editor):
                return next(s for s in altered['editors'][editor]['stages'] if s['step'] == 'read')
            capture(kind)['screenshot'] = capture(other_kind)['screenshot']
            reject(kind + ' foreign capture', 'wrong screenshot', audit, directory, altered, packages)
        else:
            state = (folder / 'state.txt').read_text()
            verify_state(kind, token, state)
            stale = state.replace(token, 'old')
            reject(kind + ' stale editor', 'wrong editor state', verify_state, kind, token, stale)
        pdf = scratch / (kind + '.pdf')
        shutil.copyfile(folder / 'export.pdf', pdf)
        verify_pdf(kind, token, pdf)
        require(pdf.with_suffix('.png').read_bytes() == (folder / 'export.png').read_bytes(),
                'render differs from the current PDF on this machine')
        other = directory / EDITORS[(i+1) % len(EDITORS)] / 'export.pdf'
        shutil.copyfile(other, pdf)
        reject(kind + ' foreign PDF', 'wrong PDF text', verify_pdf, kind, token, pdf)

    for label, reason in [('missing', 'missing or duplicate stage'), ('duplicate', 'missing or duplicate stage'),
                          ('cancelled', 'incomplete docx'), ('same PID', 'wrong editor session'),
                          ('wrong executable', 'wrong binary'), ('wrong file', 'different document path')]:
        altered = copy.deepcopy(report)
        rows = altered['editors']['docx']['stages']
        stages = {s['step']: s for s in rows}
        if label == 'missing':
            rows.pop()
        elif label == 'duplicate':
            rows.append(rows[-1])
        elif label == 'cancelled':
            rows[-1]['outcome'] = 'cancelled'
        elif label == 'same PID':
            stages['open']['pid'] = stages['reopen']['pid']
        elif label == 'wrong executable':
            stages['reopen']['binary_sha256'] = packages['previous']['binary_sha256']
        else:
            stages['reopen']['path'] = 'other.docx'
        reject(label, reason, audit, directory, altered, packages)


if __name__ == '__main__':
    if len(sys.argv) != 4:
        sys.exit('usage: journey_controls.py KEEP_DIR PREVIOUS_PACKAGE TARGET_PACKAGE')
    with tempfile.TemporaryDirectory() as work:
        controls(*(Path(arg) for arg in sys.argv[1:]), Path(work))
