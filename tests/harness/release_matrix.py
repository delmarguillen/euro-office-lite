"""Build an offline matrix from verified, unpacked official Actions artifacts.

Use a clean directory per verify run set. Under linux/, windows/ and macos/ put
run.json (gh run view with jobs, identity, status and timestamps), artifacts.json
(the artifacts array from the Actions API), and one directory per verified ZIP,
named after its artifact. Check the ZIP size and SHA-256 against the API before
unpacking. Record hashes.json as an array of {name, sha256, bytes} for extracted
files, with slash paths relative to the system directory and lowercase digests.
Set HARNESS_PREVIOUS and HARNESS_RELEASE to the expected published tags before
replay. Without either variable only the original .15 to .16 archive is supported.
The replay needs Poppler on PATH. A zero exit still requires visual review.
Require a common revision by default. For independently reviewed platform-only
changes, supply the trusted expected full SHA for each system as a JSON object.
Review the Git diff separately and never derive this file from the run results.
"""
import argparse
import hashlib
import io
import json
import math
import re
import shutil
import subprocess
import tempfile
from collections import Counter
from datetime import datetime
from pathlib import Path, PurePosixPath, PureWindowsPath
from xml.etree.ElementTree import ParseError
from zipfile import BadZipFile

import font_generation
import font_journey
import journey
import release_plan
import release_results as results
from fetch_release import sha256_of
from journey import EDITORS, STEPS, TAGS


# Keep the reviewed totals independent of the inventory used to build the rows.
FUNCTIONAL_COUNTS = {'linux': 77, 'windows': 59, 'macos': 48}


class Problem(Exception):
    def __init__(self, reason, decision='harness_error'):
        super().__init__(reason)
        self.decision = decision


def check(condition, message, decision='harness_error'):
    if not condition:
        raise Problem(message, decision)


def unique(pairs):
    data = {}
    for name, value in pairs:
        check(name not in data, 'duplicate key or observation')
        data[name] = value
    return data


def finite(value):
    number = float(value)
    check(math.isfinite(number), 'invalid JSON number')
    return number


def read(path, expected=dict):
    data = json.loads(path.read_text(encoding='utf-8-sig'), object_pairs_hook=unique,
                      parse_float=finite, parse_constant=finite)
    check(isinstance(data, expected), 'invalid JSON container')
    return data


def timestamp(value):
    return datetime.fromisoformat(value.replace('Z', '+00:00'))


class Inventory:
    """The download step verifies ZIP digests. Bind each unpacked report to that inventory."""
    def __init__(self, folder, run):
        self.base, self.run = folder, run
        self.artifacts = unique((a['name'], a) for a in read(folder / 'artifacts.json', list))
        if not (folder / 'hashes.json').exists() and (folder / 'hashes.txt').exists():
            raise Problem('legacy inventory requires verified hashes.json')
        self.hashes = unique((a['name'], a) for a in read(folder / 'hashes.json', list))

    def verify(self, path):
        relative = path.relative_to(self.base)
        name = relative.parts[0]
        run = self.run
        check(name in self.artifacts and name.endswith('-' + str(run['attempt'])), 'missing artifact for attempt')
        artifact = self.artifacts[name]
        origin = artifact['workflow_run']
        check(type(origin['id']) is int and origin['id'] == run['databaseId'] and origin['head_sha'] == run['headSha']
              and re.fullmatch('sha256:[0-9a-f]{64}', artifact['digest']), 'wrong artifact origin or digest')
        check(path.is_file(), 'missing evidence file', 'omitted')
        check(relative.as_posix() in self.hashes, 'missing file digest')
        entry = self.hashes[relative.as_posix()]
        check(type(entry['bytes']) is int and entry['bytes'] == path.stat().st_size
              and entry['sha256'] == sha256_of(path), 'wrong file size or digest')

    def read(self, path):
        self.verify(path)
        data = read(path)
        if path.name in ('result.json', 'upgrade.json'):
            check(data.get('verdict') != 'incomplete', 'job ended before first report', 'blocked')
            check('date' in data, 'missing report date')
            date = timestamp(data['date'])
            check(date.tzinfo and timestamp(self.run['startedAt']) <= date <= timestamp(self.run['updatedAt']),
                  'report date outside run')
        return data


def controls(system):
    expected = {'F1 old marker': 'stale font marker', 'F1 missing Carlito': 'expected embedded Carlito',
                'previous as target': 'unexpected package name'}
    for editor, reason in zip(EDITORS, ('expected paragraph', 'expected 47', 'expected title')):
        expected[editor + ' lost edit'] = reason
        if system == 'macos':
            expected[editor + ' foreign capture'] = 'wrong screenshot'
        else:
            expected[editor + ' stale editor'] = 'wrong editor state'
        expected[editor + ' foreign PDF'] = 'wrong PDF text'
    return expected | {'missing': 'missing or duplicate stage', 'duplicate': 'missing or duplicate stage',
                       'cancelled': 'incomplete docx', 'same PID': 'wrong editor session',
                       'wrong executable': 'wrong binary', 'wrong file': 'different document path'}


def expected(system, arch, cases):
    """Create every mandatory row before reading a single result."""
    def row(group, stage, wanted, editor=None, role='target', name='keep'):
        tag = TAGS[role]
        return dict(system=system, arch=arch, group=group, stage=stage, editor=editor, round=name,
                    version=tag[1:], package=release_plan.filename(system, arch, tag), expected=wanted,
                    observed=None, seconds=None, decision='omitted', reason='missing evidence')

    rows = []
    for case in sorted(k for k in cases if cases[k]):
        source = (Path(__file__).with_name('cases') / (case + '.toml')).read_text(encoding='utf-8')
        wanted = re.search(r'^expect\s*=\s*"([^"]+)"', source, re.M).group(1)
        rows.append(row('functional', case, wanted, name=None))
    for name, losses in results.LOSSES.items():
        rows.append(row('upgrade', name, {key: key not in losses for key in sorted(results.CHECKS)}, name=name))
    for label, reason in controls(system).items():
        rows.append(row('control', label, reason))
    for editor in EDITORS:
        wanted = dict(journey.EXPECTED)
        if system == 'macos':
            wanted['read'] = journey.MAC_READ
        elif editor == 'pptx':
            wanted['edit'] = 'edited title observed in the app before save'
        for step in STEPS:
            rows.append(row('journey', step, wanted[step], editor))
    for step in ('previous', 'first', 'target'):
        rows.append(row('f1', step, 'passed', 'docx', 'previous' if step == 'previous' else 'target'))
    return rows


PARTIAL = object()


def evaluate(rows, function, *args):
    """Credit a group only after its inventory and cross-checks have passed."""
    try:
        value = function(*args)
    except Problem as error:
        decision, reason = error.decision, str(error)
    except FileNotFoundError:
        decision, reason = 'omitted', 'missing evidence file'
    except OSError:
        decision, reason = 'blocked', 'unreadable evidence'
    except (ValueError, TypeError, LookupError, AttributeError, OverflowError, BadZipFile, ParseError) as error:
        # Never propagate raw paths, XML, editor text or an exception from an archive.
        decision, reason = 'harness_error', 'invalid evidence in ' + function.__name__ + ' (' + type(error).__name__ + ')'
    else:
        if value is PARTIAL:
            return
        for row in rows:
            row.update(decision='passed', reason=None)
        return value
    for row in rows:
        row.update(decision=decision, reason=reason)


def seconds(item):
    value = item['seconds']
    check(type(value) in (int, float) and math.isfinite(value) and value >= 0, 'invalid duration')
    return value


def run_info(folder, system, rows, errors):
    run = read(folder / 'run.json')
    for key in ('databaseId', 'attempt'):
        check(type(run[key]) is int and run[key] > 0, 'invalid run identifier')
    url = f"https://github.com/{release_plan.REPO}/actions/runs/{run['databaseId']}"
    check(re.fullmatch('[0-9a-f]{40}', run['headSha']) and run['event'] == 'workflow_dispatch'
          and run['headBranch'] and run['url'].rstrip('/') in (url, f"{url}/attempts/{run['attempt']}"),
          'wrong run identity')
    for row in rows:
        row.update(run=run['databaseId'], attempt=run['attempt'], sha=run['headSha'], url=run['url'],
                   run_conclusion=run['conclusion'])
    if run['status'] != 'completed' or run['conclusion'] != 'success':
        errors.append(system + ' run unsuccessful or incomplete')
    jobs = run['jobs']
    required = ['select'] + (['selftest-windows'] if system == 'windows' else [])
    for name in required:
        matches = [j for j in jobs if j['name'] == name]
        if len(matches) != 1 or matches[0]['status'] != 'completed' or matches[0]['conclusion'] != 'success':
            errors.append(system + ' missing, failed or duplicate ' + name)
    for kind in ('harness', 'upgrade'):
        for arch in release_plan.SUFFIXES[system]:
            pattern = rf'{kind}-{system} \((?:[^()]*, *)?{arch}(?:, [^()]*)?\)'
            matches = [j for j in jobs if re.fullmatch(pattern, j['name'])]
            if len(matches) != 1:
                errors.append(f'{kind}-{system} {arch} missing or duplicate matrix job')
                job = dict(status='unverified', conclusion=None)
            else:
                job = matches[0]
                check(not any(other in job['name'] for other in release_plan.SUFFIXES[system] if other != arch),
                      'ambiguous matrix job')
            passed = job['status'] == 'completed' and job['conclusion'] == 'success'
            if not passed:
                errors.append(f'{kind}-{system} {arch} unsuccessful or incomplete')
            for row in rows:
                if row['arch'] == arch and (row['group'] == 'functional') == (kind == 'harness'):
                    row.update(job_conclusion=job['conclusion'], job_status=job['status'])
    created, started, updated = [timestamp(run[k]) for k in ('createdAt', 'startedAt', 'updatedAt')]
    check(created <= started <= updated, 'invalid run times')
    return dict(run, wall_seconds=(updated - started).total_seconds(), queue_seconds=(started - created).total_seconds())


def identity(pilot, system, arch, inventory, roles=TAGS):
    manifest = inventory.read(pilot / 'pilot-manifest.json')
    release_plan.validate(system, TAGS, manifest)
    packages = {}
    for role in roles:
        tag = TAGS[role]
        package = inventory.read(pilot / f'official-{role}.json')
        check(all(package[k] == v for k, v in manifest[arch][role].items()), 'package manifest mismatch')
        path = (PureWindowsPath if system == 'windows' else PurePosixPath)(package['path'])
        check(package['system'] == system and package['arch'] == arch and package['role'] == role
              and package['version'] == tag[1:] and path.is_absolute() and '..' not in path.parts
              and re.fullmatch('[0-9a-f]{64}', package['binary_sha256']), 'wrong installed identity')
        if system == 'linux':
            check(str(path) == '/usr/bin/euro-office-lite', 'wrong Linux executable')
        elif system == 'windows':
            check(path.name.lower() == 'euro-office-lite.exe', 'wrong Windows executable')
        else:
            check(path.parent.name == 'MacOS' and path.parent.parent.name == 'Contents', 'wrong Mac executable')
        signature = 'Developer ID' if system == 'macos' else 'not required'
        check(package['signature'] == signature, 'wrong signature policy')
        packages[role] = package
    if len(packages) == 2:
        check(packages['previous']['binary_sha256'] != packages['target']['binary_sha256'], 'unchanged binary')
    return manifest, packages


def case_result(row, cases):
    check(row['stage'] in cases, 'missing functional case', 'omitted')
    case = cases[row['stage']]
    row.update(observed=case['observed'], seconds=seconds(case))
    check(case['expected'] == row['expected'], 'functional expectation mismatch')
    check(case['observed'] != 'skipped' and not case.get('skipped'), 'skipped case', 'omitted')
    check(case['ok'] is True and case['observed'] == row['expected'], 'functional mismatch', 'failed')


def functional(directory, packages, cases, rows, inventory):
    data = inventory.read(directory / 'result.json')
    target = packages['target']
    cases_by_id = unique((r['case'], r) for r in data['cases'])
    for row in rows:
        evaluate([row], case_result, row, cases_by_id)
    expected = {'target': target}
    if target['system'] == 'linux':
        # run.sh unpacks the previous DEB under RUNNER_TEMP/harness without installing it.
        # Only its path differs from the installed upgrade evidence.
        previous = packages['previous']
        binary = PurePosixPath(data['official']['previous']['path'])
        suffix = PurePosixPath('harness/previous/data' + previous['path'])
        check(binary.is_absolute() and '..' not in binary.parts and binary.parts[-len(suffix.parts):] == suffix.parts,
              'wrong extracted Linux executable')
        expected['previous'] = dict(previous, path=str(binary))
    check(data['official'] == expected
          and data['package'] == target['version'] and data['binary_sha256'] == target['binary_sha256'],
          'functional package mismatch')
    if any(row['decision'] != 'passed' for row in rows):
        return PARTIAL
    check(data['coverage_errors'] == [], 'functional coverage mismatch')
    results.validate_cases(data, cases)


def upgrade(path, packages, row, keep, inventory):
    data = inventory.read(path)
    row.update(observed=unique((c['check'], c['ok']) for c in data['checks']), seconds=seconds(data))
    # release_results annotates even an earlier successful keep when the job later fails.
    later_failure = (row['job_conclusion'] == 'failure' and data['coverage_errors'] == ['job status: failure'])
    check(data['official'] == packages and (data['coverage_errors'] == [] or later_failure),
          'upgrade package or coverage mismatch')
    for key, role in [('from', 'previous'), ('to', 'target')]:
        check(data[key] == packages[role]['name'] and data[key + '_binary_sha256'] == packages[role]['binary_sha256'],
              'wrong round identity')
    check(data.get('from_id') == data.get('to_id') == 'org.euro-office.lite', 'wrong upgrade application ID')
    check(data['verdict'] == 'ok', 'unexpected round verdict', 'failed')
    results.validate_round(row['stage'], data)
    if row['stage'] == 'keep':
        check(data == inventory.read(keep / 'upgrade.json'), 'different pilot keep')
    return data


def negatives(path, rows, inventory):
    check(path.is_file(), 'missing control log', 'omitted')
    inventory.verify(path)
    raw = path.read_bytes()
    lines = raw.decode('utf-16' if raw.startswith((b'\xff\xfe', b'\xfe\xff')) else 'utf-8-sig').splitlines()
    observed = unique(line[3:].split(': ', 1) for line in lines if line.startswith('OK '))
    check(observed.keys() <= {row['stage'] for row in rows}, 'unexpected negative control')
    for row in rows:
        row['observed'] = observed.get(row['stage'])
        if row['observed'] is None:
            row.update(decision='omitted', reason='missing negative control')
        elif row['observed'] != row['expected']:
            row.update(decision='harness_error', reason='wrong negative control reason')
        else:
            row.update(decision='passed', reason=None)
    return PARTIAL


def report_for(folder, inventory):
    run = inventory.run
    report = inventory.read(folder / 'results.json')
    check(report['run'] == str(run['databaseId']) and report['attempt'] == str(run['attempt'])
          and report['sha'] == run['headSha'] and report['round'] == 'keep'
          and report['visual_review'] == 'pending', 'wrong pilot run or review')
    return report


def observed(row, item):
    outcome = item['outcome']
    row['observed'] = outcome
    if 'seconds' in item:
        row['seconds'] = seconds(item)
    if outcome in ('not-run', 'blocked', 'cancelled', 'failed'):
        result = {'not-run': 'omitted', 'cancelled': 'blocked'}.get(outcome, outcome)
        raise Problem('reported ' + outcome + ' at ' + row['stage'], result)
    check(outcome == 'passed', 'unknown outcome')
    check(row['seconds'] is not None, 'missing duration')


def replay_pdf(pdf, kind, token):
    # Poppler writes a new render and font list. Never overwrite the original evidence.
    try:
        with tempfile.TemporaryDirectory() as work:
            local = Path(work) / 'export.pdf'
            shutil.copyfile(pdf, local)
            journey.verify_pdf(kind, token, local)
            if kind == 'carlito':
                font_journey.check_fonts(local.with_suffix('.fonts').read_text())
    except FileNotFoundError as error:
        raise Problem('missing PDF tool or output', 'blocked') from error
    except (ValueError, ParseError, subprocess.SubprocessError) as error:
        raise Problem('PDF replay failed') from error


def rendered(folder, digest, render, kind, token):
    pdf = folder / 'export.pdf'
    with pdf.open('rb') as stream:
        check(re.match(rb'%PDF-[12]\.[0-9][\r\n]', stream.read(10)), 'invalid PDF signature')
        stream.seek(max(0, pdf.stat().st_size - 1024))
        check(stream.read().rstrip().endswith(b'%%EOF'), 'invalid PDF ending')
    check(sha256_of(pdf) == digest, 'wrong PDF digest')
    try:
        # Poppler renders the single page at 110 dpi as non-interlaced RGB.
        actual = journey.mac_png_digest(folder / 'export.png')
    except ValueError as error:
        raise Problem('invalid PNG render') from error
    check(actual == render, 'wrong PNG render digest')
    replay_pdf(pdf, kind, token)


def stage_result(folder, row, report):
    editor, stage = row['editor'], row['stage']
    row['directory'] = editor
    if stage in ('read', 'export'):
        row['visual_review'] = 'pending'
    check(editor in report['editors'], 'missing editor', 'omitted')
    item = report['editors'][editor]
    check(re.fullmatch('[a-f0-9]{8}', item['token']), 'invalid document token')
    stages = unique((s['step'], s) for s in item['stages'])
    check(stage in stages, 'missing journey stage', 'omitted')
    step = stages[stage]
    observed(row, step)
    check(step['expected'] == row['expected'], 'wrong stage expectation')
    if stage == 'export':
        path = PureWindowsPath if row['system'] == 'windows' else PurePosixPath
        doc = path(stages['input']['path'])
        check(doc.is_absolute() and doc.with_name('export.pdf') == path(step['path']), 'wrong export path')
        rendered(folder / editor, step['sha256'], step['render'], editor, item['token'])
    if stage == 'read':
        row['files'] = [p.name for p in sorted((folder / editor).iterdir()) if p.is_file()]


def journeys(folder, inventory, packages, rows):
    report = report_for(folder, inventory)
    check(report['format_version'] == journey.REPORT_VERSION and report.get('source', 'upgrade') == 'upgrade'
          and report['packages'] == packages, 'wrong journey format, packages or source')
    for row in rows:
        evaluate([row], stage_result, folder, row, report)
    # audit requires a complete report. Preserve the individual observations
    # but withhold end-to-end credit if any prerequisite is missing.
    if any(row['decision'] != 'passed' for row in rows):
        return PARTIAL
    journey.audit(folder, report, packages)
    for row in rows:
        row['audited'] = True


def fonts(folder, inventory, packages, rows, keep):
    report = report_for(folder, inventory)
    rows[-1]['visual_review'] = 'pending'
    for row in rows:
        evaluate([row], observed, row, report.get(row['stage'], {'outcome': 'not-run'}))
    if any(row['decision'] != 'passed' for row in rows):
        return PARTIAL
    check(keep, 'unqualified keep', 'blocked')
    token = report['token']
    reference = io.BytesIO()
    font_journey.fixture(reference, token)
    digest = hashlib.sha256(reference.getvalue()).hexdigest()
    doc = folder / f'carlito-{token}.docx'
    check(sha256_of(doc) == digest, 'wrong F1 input')
    before, first, after = (report[k] for k in ('previous', 'first', 'target'))
    system = packages['target']['system']
    path = PureWindowsPath if system == 'windows' else PurePosixPath
    for row in rows:
        role = row['stage']
        item = report[role]
        package = packages['previous' if role == 'previous' else 'target']
        font_generation.validate_snapshot(item['cache'], package)
        check(item['pid'] == item['cache']['pid'] and item['binary_sha256'] == package['binary_sha256']
              and row['seconds'] > 0, 'wrong F1 process')
        if role == 'first':
            started = next(c for c in keep['checks'] if c['check'] == 'started')
            check(item['step'] == 'generation' and started['detail'] == f"pid {item['pid']}", 'wrong recovery PID')
        else:
            launch = 'open' if role == 'previous' else 'reopen'
            check(item['step'] == 'close' and item['exit'] == journey.exit_status(folder, launch)
                  and item['pid'] == int((folder / (launch + '.pid')).read_text())
                  and item['sha256'] == digest and item['package'] == package, 'wrong F1 session')
        row['files'] = [p.name for p in sorted(folder.iterdir()) if p.is_file()]
    check(before['path'] == after['path'] and path(after['path']).is_absolute() and path(after['path']).name == doc.name
          and len({before['pid'], first['pid'], after['pid']}) == 3, 'wrong F1 path or reused PID')
    for item in (first, after):
        font_generation.validate_transition(before['cache'], item['cache'])
    for key in ('generation_path', 'marker_sha256', 'marker_mtime_ns', 'all_fonts_sha256', 'font_selection_sha256'):
        check(first['cache'][key] == after['cache'][key], 'changed F1 generation after recovery')
    rendered(folder, after['pdf'], after['render'], 'carlito', token)
    check(after['screenshot'] == journey.screenshot_digest(folder, after['pid'], mac=system == 'macos')
          and after['fonts'] == (folder / 'export.fonts').read_text(), 'wrong F1 evidence')
    font_journey.check_fonts(after['fonts'])


def layout(base, system, arch, run):
    attempt = run['attempt']
    pilot = base / f"pilot-{system}-{arch}-{run['databaseId']}-{attempt}"
    harness = base / f'harness-{system}-{arch}-result-{attempt}'
    upgrade_dir = base / f'upgrade-{system}-{arch}-result-{attempt}'
    for prefix, folder in [(f'pilot-{system}-{arch}-', pilot), (f'harness-{system}-{arch}-result-', harness),
                           (f'upgrade-{system}-{arch}-result-', upgrade_dir)]:
        for other in base.glob(prefix + '*'):
            if other != folder and other.is_dir():
                # Other numbered attempts are not substitutes for this one.
                suffix = other.name[len(prefix):]
                pattern = r'[1-9][0-9]*-[1-9][0-9]*' if folder == pilot else r'[1-9][0-9]*'
                if re.fullmatch(pattern, suffix) and int(suffix.split('-')[-1]) != attempt:
                    continue
                raise Problem('duplicate or unexpected artifact directory')
    for folder, allowed in [(harness, {'result.json'}), (upgrade_dir, {k + '/upgrade.json' for k in results.LOSSES}),
                            (pilot, {'pilot-manifest.json', 'official-previous.json', 'official-target.json',
                                     'upgrade/keep/upgrade.json', 'upgrade/keep/journeys/results.json',
                                     'upgrade/keep/f1/results.json'})]:
        files = {p.relative_to(folder).as_posix() for p in folder.rglob('*.json')}
        if folder == upgrade_dir and files == {'incomplete/upgrade.json'}:
            continue
        check(files <= allowed, 'duplicate or unexpected JSON evidence')
    return harness, upgrade_dir, pilot


def inspect_scope(base, system, arch, inventory, cases, rows):
    def group(label):
        return [row for row in rows if row['group'] == label]

    paths = evaluate(rows, layout, base, system, arch, inventory.run)
    if not paths:
        return
    harness, upgrade_dir, pilot = paths
    keep = pilot / 'upgrade/keep'
    sources = {'functional': harness / 'result.json', 'control': pilot / 'pilot-controls.log',
               'journey': keep / 'journeys/results.json', 'f1': keep / 'f1/results.json'}
    diagnostic = upgrade_dir / 'incomplete/upgrade.json'
    if diagnostic.is_file():
        sources['upgrade'] = diagnostic
    for row in rows:
        source = sources.get(row['group'], upgrade_dir / row['stage'] / 'upgrade.json')
        row.update(source=source.relative_to(base.parent).as_posix(),
                   manifest=(pilot / 'pilot-manifest.json').relative_to(base.parent).as_posix())
    evidence = evaluate(rows, identity, pilot, system, arch, inventory)
    if not evidence:
        if diagnostic.is_file():
            # Keep observations from the other job, but never award credit without the pair.
            data = evaluate([], inventory.read, harness / 'result.json')
            if data:
                def index_cases():
                    return unique((r['case'], r) for r in data['cases'])
                by_id = evaluate([], index_cases) or {}
                for row in group('functional'):
                    evaluate([], case_result, row, by_id)
            def early_identity():
                inventory.verify(diagnostic)
                info = read(diagnostic)
                check(info['verdict'] == 'incomplete' and info['coverage_errors'], 'invalid upgrade diagnostic')
                verified = {}
                for role in TAGS:
                    result = evaluate([], identity, pilot, system, arch, inventory, [role])
                    if result and result[1][role] == info['official'].get(role):
                        verified[role] = result[1][role]['binary_sha256']
                for row in group('upgrade'):
                    row['verified_roles'] = verified
                raise Problem('job ended before first report', 'blocked')
            evaluate(group('upgrade'), early_identity)
        return
    manifest, packages = evidence
    for row in rows:
        package = packages['previous' if row['stage'] == 'previous' and row['group'] == 'f1' else 'target']
        row.update(binary_sha256=package['binary_sha256'], package_sha256=package['sha256'])
    evaluate(group('functional'), functional, harness, packages, cases, group('functional'), inventory)
    validated = {}
    if diagnostic.is_file():
        def check_diagnostic():
            inventory.read(diagnostic)
            raise Problem('invalid upgrade diagnostic')
        evaluate(group('upgrade'), check_diagnostic)
        for label in ('control', 'journey', 'f1'):
            for row in group(label):
                row.update(decision='omitted', reason='no upgrade report')
        return manifest, packages
    for row in group('upgrade'):
        name = row['stage']
        validated[name] = evaluate([row], upgrade, upgrade_dir / name / 'upgrade.json', packages, row, keep, inventory)
    evaluate(group('control'), negatives, pilot / 'pilot-controls.log', group('control'), inventory)
    evaluate(group('journey'), journeys, keep / 'journeys', inventory, packages, group('journey'))
    evaluate(group('f1'), fonts, keep / 'f1', inventory, packages, group('f1'), validated['keep'])
    if not validated['keep']:
        for row in group('control') + group('journey') + group('f1'):
            if row['decision'] == 'passed':
                row.update(decision='blocked', reason='unqualified keep')
    return manifest, packages


def aggregate(root, sha=None, *, reviewed_heads=None):
    root = Path(root)
    cases = {system: results.inventory(system) for system in release_plan.SUFFIXES}
    scopes = {(s, a): expected(s, a, cases[s]) for s, arches in release_plan.SUFFIXES.items() for a in arches}
    rows = [row for group in scopes.values() for row in group]
    runs, inventories, packages, errors, ci_errors = {}, {}, {}, [], []
    for system in cases:
        subset = [row for row in rows if row['system'] == system]
        run = evaluate(subset, run_info, root / system, system, subset, ci_errors)
        if run:
            runs[system] = run
            inventories[system] = evaluate(subset, Inventory, root / system, run)
    heads = {run['headSha'] for run in runs.values()}
    counts_by_system = {system: sum(items.values()) for system, items in cases.items()}
    if counts_by_system != FUNCTIONAL_COUNTS:
        errors.append('functional inventory changed')
    if reviewed_heads is not None:
        actual = {system: run['headSha'] for system, run in runs.items()}
        if sha is not None or set(actual) != set(cases) or actual != reviewed_heads:
            errors.append('different or incomplete reviewed Harness revisions')
    elif len(heads) > 1 or (sha is not None and heads != {sha}):
        errors.append('different Harness SHA')
    if len({r['databaseId'] for r in runs.values()}) != len(runs):
        errors.append('duplicate run ID')
    manifests, releases, assets = {}, {}, set()
    for (system, arch), subset in scopes.items():
        if not inventories.get(system):
            continue
        evidence = inspect_scope(root / system, system, arch, inventories[system], cases[system], subset)
        if not evidence:
            continue
        manifest, pair = evidence
        packages.setdefault(system, {})[arch] = pair
        if manifests.setdefault(system, manifest) != manifest:
            errors.append('inconsistent manifests')
        for role, package in pair.items():
            if releases.setdefault(role, package['release_id']) != package['release_id']:
                errors.append('inconsistent release IDs')
            if package['asset_id'] in assets:
                errors.append('duplicate package asset')
            assets.add(package['asset_id'])
    if errors:
        for row in rows:
            if row['decision'] == 'passed':
                row.update(decision='harness_error', reason=errors[0])
    # A failed run vetoes the aggregate. Do not replace unrelated observations
    # or erase the time and outcome of the stage responsible for the failure.
    errors.extend(ci_errors)
    counts = Counter(row['decision'] for row in rows)
    groups = {}
    for label in ('functional', 'upgrade', 'control', 'journey', 'f1'):
        cells = {}
        for row in rows:
            if row['group'] == label:
                key = row['system'], row['arch'], row['editor'] or row['stage']
                row['credited'] = (row['decision'] == 'passed' and row['job_status'] == 'completed'
                                   and row['job_conclusion'] == 'success'
                                   and (label != 'journey' or row.get('audited') is True))
                cells.setdefault(key, []).append(row['credited'])
        groups[label] = dict(expected=len(cells), passed=sum(all(cell) for cell in cells.values()))
    reasons = Counter(row['reason'] for row in rows if row['decision'] != 'passed')
    summary = dict(automated_complete=not errors and all(r['credited'] for r in rows), visual_review='pending',
                   decisions=dict(counts), groups=groups, errors=sorted(set(errors)), reasons=dict(reasons))
    return dict(tags=TAGS, runs=runs, packages=packages, rows=rows, summary=summary,
                reviewed_heads=reviewed_heads)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument('root', type=Path)
    revisions = parser.add_mutually_exclusive_group(required=True)
    revisions.add_argument('--sha', action='append', help='required full Harness revision')
    revisions.add_argument('--reviewed-heads', type=Path, action='append',
                           help='trusted JSON with linux, windows and macos SHAs')
    args = parser.parse_args()
    if len(args.sha or args.reviewed_heads) != 1:
        parser.error('supply exactly one revision source')
    expected_heads = read(args.reviewed_heads[0]) if args.reviewed_heads else None
    matrix = aggregate(args.root, args.sha[0] if args.sha else None, reviewed_heads=expected_heads)
    print(json.dumps(matrix, indent=2, allow_nan=False))
    raise SystemExit(0 if matrix['summary']['automated_complete'] else 1)
