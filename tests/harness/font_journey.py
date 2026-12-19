"""Font cache continuity on a single disposable upgrade profile, without cache manipulation."""
import json
import os
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from fetch_release import sha256_of
from font_generation import snapshot, validate_snapshot, validate_transition
from journey import (HERE, TAGS, JourneyBlocked, binary_digest, exit_status, process_matches, read,
                     record_cleanup, screenshot_digest, verify_pdf)
from journey_files import WORD, NS, oo, require, word
from release_plan import validate
from release_results import validate_round


def fixture(path, token):
    require(re.fullmatch('[0-9a-f]{8}', token), 'invalid F1 token')
    parts = word(token)
    runs = []
    for label, weight in [('Regular', ''), ('Bold', '<w:b/>')]:
        runs.append('<w:p><w:r><w:rPr><w:rFonts w:ascii="Carlito" w:hAnsi="Carlito" '
                    'w:eastAsia="Carlito" w:cs="Carlito"/>'
                    f'{weight}<w:sz w:val="32"/></w:rPr><w:t>{label} {token}</w:t></w:r></w:p>')
    parts[WORD] = (oo.XML + f'<w:document xmlns:w="{NS["w"]}"><w:body>' +
                   ''.join(runs) + '<w:sectPr/></w:body></w:document>')
    oo.write_package(path, parts.items())


def check_fonts(text):
    names = set()
    for line in text.splitlines()[2:]:
        fields = line.split()
        require(len(fields) >= 7 and fields[-5] == 'yes', 'font not embedded')
        name = re.sub(r'^[A-Z]{6}\+', '', fields[0])
        names.add('Carlito' if name == 'Carlito-Regular' else name)
    require(names == {'Carlito', 'Carlito-Bold'}, 'expected embedded Carlito regular and bold')


def identity(role):
    env = os.environ
    arch = env['HARNESS_ARCH']
    system = {'linux': 'linux', 'darwin': 'macos', 'win32': 'windows'}[sys.platform]
    require(env['HARNESS_MODE'] == 'release' and env['HARNESS_JOURNEYS'] == env['HARNESS_F1'] == '1'
            and env['HARNESS_PREVIOUS'] == TAGS['previous'] and env['HARNESS_RELEASE'] == TAGS['target']
            and env['GITHUB_ACTIONS'] == 'true', 'expected official verification on CI')
    manifest = json.loads(env['HARNESS_MANIFEST'])
    validate(system, TAGS, manifest)
    package = read(Path(env['RUNNER_TEMP']) / f'official-{role}.json')
    require(all(package[k] == v for k, v in manifest[arch][role].items())
            and package['version'] == TAGS[role][1:] and package['role'] == role
            and package['arch'] == arch and package['system'] == system, 'wrong F1 package')
    return package


def adapter_for(package):
    if package['system'] == 'windows':
        from journey_windows import Windows
        return Windows(package, False)
    if package['system'] == 'macos':
        from journey_macos import Mac
        return Mac(package)
    require(package['path'] == '/usr/bin/euro-office-lite', 'unexpected installed binary')


def unique_process(package, doc, pid):
    if package['system'] == 'windows':
        from journey_windows import powershell
        powershell('unique', doc, pid)
        return
    pattern = ['-x', 'euro-office-lit'] if package['system'] == 'linux' else ['-f', package['path']]
    pids = subprocess.check_output(['pgrep', *pattern], timeout=10).split()
    if pids != [str(pid).encode()]:
        raise JourneyBlocked('ambiguous font generation owner')


def exercise(folder, doc, role, row, package, token):
    adapter = adapter_for(package)
    launch = 'open' if role == 'previous' else 'reopen'
    pid = None

    def verify():
        if adapter:
            return adapter.verify(pid, doc)
        process_matches(pid, doc, package)
        return binary_digest(pid, package)

    def gui(action, argument=''):
        if adapter:
            return adapter.action(action, doc, argument)
        if pid:
            verify()
        with (folder / 'actions.log').open('a') as stream:
            subprocess.run(['bash', HERE / 'journey.sh', action, doc, str(pid or ''), argument],
                           timeout=230, check=True, stdout=stream, stderr=subprocess.STDOUT)

    try:
        row.update(step=launch, path=str(doc), package=package, sha256=sha256_of(doc))
        gui(launch)
        pid = int((folder / (launch + '.pid')).read_text())
        row.update(pid=pid, binary_sha256=verify(), step='generation')
        unique_process(package, doc, pid)
        row['cache'] = snapshot(package, pid)
        validate_snapshot(row['cache'], package)
        unique_process(package, doc, pid)
        verify()
        if role == 'target':
            row.update(step='capture')
            gui('read')
            row['screenshot'] = screenshot_digest(folder, pid, mac=package['system'] == 'macos')
            row.update(step='export')
            pdf = folder / 'export.pdf'
            require(not pdf.exists(), 'preexisting F1 PDF')
            gui('export')
            verify()
            verify_pdf('carlito', token, pdf)
            fonts = pdf.with_suffix('.fonts').read_text()
            check_fonts(fonts)
            row.update(pdf=sha256_of(pdf), fonts=fonts, render=sha256_of(pdf.with_suffix('.png')))
        row.update(step='close')
        gui('close', launch)
        row['exit'] = exit_status(folder, launch)
        if not adapter:
            require(not Path(f'/proc/{pid}').exists(), 'F1 process still alive')
        pid = None
        require(row['sha256'] == sha256_of(doc), 'F1 document changed')
    finally:
        if adapter and adapter.process is not None:
            row['cleanup'] = adapter.cleanup()
        elif not adapter and pid and Path(f'/proc/{pid}').exists():
            row['cleanup'] = record_cleanup(gui, folder, launch)


def audit(folder, report, packages):
    run = os.environ
    require(report['run'] == run['GITHUB_RUN_ID'] and report['attempt'] == run['GITHUB_RUN_ATTEMPT']
            and report['sha'] == run['GITHUB_SHA'] and report['round'] == 'keep'
            and report['visual_review'] == 'pending', 'wrong F1 run')
    token = report['token']
    doc = folder / f'carlito-{token}.docx'
    with tempfile.TemporaryDirectory() as work:
        reference = Path(work) / 'reference.docx'
        fixture(reference, token)
        digest = sha256_of(reference)
    require(sha256_of(doc) == digest, 'wrong F1 document')
    keep = read(folder.parent / 'upgrade.json')
    validate_round('keep', keep)
    for role, key, launch in [('previous', 'from', 'open'), ('target', 'to', 'reopen')]:
        item, package = report[role], packages[role]
        require(item['step'] == 'close' and item['exit'] == exit_status(folder, launch)
                and item['pid'] == int((folder / (launch + '.pid')).read_text())
                and item['pid'] == item['cache']['pid'] and item['seconds'] > 0
                and item['path'] == str(doc) and item['sha256'] == digest,
                'wrong F1 session')
        require(item['package'] == package and keep[key] == package['name']
                and item['binary_sha256'] == package['binary_sha256'] == keep[key + '_binary_sha256'],
                'wrong F1 binary')
        validate_snapshot(item['cache'], package)
    before, first, after = report['previous'], report['first'], report['target']
    started = next(c['detail'] for c in keep['checks'] if c['check'] == 'started')
    require(first['outcome'] == 'passed' and first['seconds'] > 0
            and first['pid'] == first['cache']['pid'] and started == f"pid {first['pid']}"
            and first['binary_sha256'] == packages['target']['binary_sha256'], 'wrong first upgraded process')
    require(len({item['pid'] for item in (before, first, after)}) == 3, 'same F1 process')
    validate_snapshot(first['cache'], packages['target'])
    validate_transition(before['cache'], first['cache'])
    validate_transition(before['cache'], after['cache'])
    require(all(first['cache'][key] == after['cache'][key] for key in
                ('generation_path', 'marker_sha256', 'marker_mtime_ns', 'all_fonts_sha256', 'font_selection_sha256')),
            'font cache changed after first upgraded launch')
    require(after['screenshot'] == screenshot_digest(folder, after['pid'], mac=packages['target']['system'] == 'macos')
            and after['pdf'] == sha256_of(folder / 'export.pdf')
            and after['render'] == sha256_of(folder / 'export.png')
            and after['fonts'] == (folder / 'export.fonts').read_text(), 'wrong F1 evidence')
    check_fonts(after['fonts'])


def replay(folder, packages, scratch, reject):
    report = read(folder / 'results.json')
    require(all(report[k]['outcome'] == 'passed' for k in TAGS), 'incomplete F1')
    audit(folder, report, packages)
    pdf = scratch / 'carlito.pdf'
    shutil.copyfile(folder / 'export.pdf', pdf)
    verify_pdf('carlito', report['token'], pdf)
    require(pdf.with_suffix('.png').read_bytes() == (folder / 'export.png').read_bytes()
            and pdf.with_suffix('.fonts').read_bytes() == (folder / 'export.fonts').read_bytes(),
            'F1 render or fonts differ from PDF')
    item = report['target']['cache']
    stale = dict(item, marker=report['previous']['cache']['marker'])
    reject('F1 old marker', 'stale font marker', validate_snapshot, stale, packages['target'])
    wrong = report['target']['fonts'].replace('Carlito', 'Other')
    reject('F1 missing Carlito', 'expected embedded Carlito', check_fonts, wrong)


def first_launch(root, pid, row):
    # The first upgraded process recovers a document. Sample it before the
    # ordinary keep check closes the app, then compare with the PDF session.
    package = identity('target')
    exe = Path(package['path'])
    if package['system'] == 'linux':
        require(Path(f'/proc/{pid}/exe').samefile(exe), 'wrong first executable')
    elif package['system'] == 'macos':
        actual = subprocess.check_output(['/bin/ps', '-ww', '-p', str(pid), '-o', 'comm='], timeout=10)
        require(os.fsdecode(actual).strip() == str(exe), 'wrong first executable')
    unique_process(package, root, pid)
    row.update(step='generation', pid=pid, binary_sha256=sha256_of(exe))
    require(row['binary_sha256'] == package['binary_sha256'], 'wrong first binary')
    row['cache'] = snapshot(package, pid)
    unique_process(package, root, pid)


def run(root, role, pid=None):
    folder = root / 'f1'
    path = folder / 'results.json'
    env = os.environ
    if role == 'previous':
        folder.mkdir()
        report = dict(run=env['GITHUB_RUN_ID'], attempt=env['GITHUB_RUN_ATTEMPT'], sha=env['GITHUB_SHA'],
                      round='keep', token=secrets.token_hex(4), visual_review='pending',
                      previous={'outcome': 'not-run'}, first={'outcome': 'not-run'}, target={'outcome': 'not-run'})
    else:
        report = read(path)
        require(report['previous']['outcome'] == 'passed' and report['target']['outcome'] == 'not-run'
                and report['first']['outcome'] == ('passed' if role == 'target' else 'not-run'),
                'F1 order')
    row = report[role]
    row.update(outcome='blocked', step='prepare')
    start = time.monotonic()
    try:
        if role == 'first':
            first_launch(root, pid, row)
            validate_transition(report['previous']['cache'], row['cache'])
            row['outcome'] = 'passed'
            return
        token = report['token']
        require(re.fullmatch('[0-9a-f]{8}', token), 'invalid F1 token')
        doc = folder / f'carlito-{token}.docx'
        package = identity(role)
        if role == 'previous':
            fixture(doc, token)
        else:
            validate_round('keep', read(root / 'upgrade.json'))
            require(report['previous']['path'] == str(doc) and report['previous']['sha256'] == sha256_of(doc),
                    'wrong F1 input on upgrade')
        exercise(folder, doc, role, row, package, token)
        row['seconds'] = round(time.monotonic() - start, 3)
        if role == 'target':
            audit(folder, report, {k: identity(k) for k in TAGS})
        row['outcome'] = 'passed'
    except (ValueError, LookupError, OSError, JourneyBlocked, subprocess.SubprocessError) as error:
        if isinstance(error, ValueError):
            row['outcome'] = 'failed'
        row['reason'] = str(error) if isinstance(error, (ValueError, LookupError, JourneyBlocked)) else type(error).__name__
        sys.exit(f"F1 {role} {row['step']}: {row['reason']}")
    finally:
        row['seconds'] = round(time.monotonic() - start, 3)
        path.write_text(json.dumps(report, indent=2), encoding='utf-8')


if __name__ == '__main__':
    role, root, *args = sys.argv[1:]
    require((role in TAGS and not args) or (role == 'first' and len(args) == 1), 'unknown F1 phase')
    run(Path(root).resolve(), role, int(args[0]) if args else None)
