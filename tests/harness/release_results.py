"""Reject incomplete official results and bind each report to its verified install."""
import json
import os
import re
import sys
from pathlib import Path

from release_identity import require

CHECKS = {'started', 'binary-is-new', 'recover-offered', 'recover-text',
          'setting-kept', 'recent-kept', 'log-in-cache'}
LOSSES = {'keep': set(), 'lose-recent': {'recent-kept'},
          'lose-recover': {'recover-offered', 'recover-text'}, 'lose-setting': {'setting-kept'}}


def validate_round(name, result):
    lost = '' if name == 'keep' else name[5:]
    require(result['lost'] == lost and result['verdict'] == 'ok', 'unexpected round or verdict')
    rows = result['checks']
    require(len(rows) == len(CHECKS) and {r['check'] for r in rows} == CHECKS, 'incomplete checks')
    for row in rows:
        key = row['check']
        expected = key not in LOSSES[name]
        require(not row.get('skipped'), f'{name}: skipped {key}')
        require(row['ok'] is expected and row['expected_ok'] is expected, f'{name}: wrong {key}')
        if key == 'recover-offered' and not expected:
            require(row['detail'] == 'log: [RECOVER] candidates=0', 'missing zero recovery count')


def inventory(system):
    # Match the single-line platforms field accepted by the shell harness.
    cases = {}
    for path in Path(__file__).with_name('cases').glob('*.toml'):
        match = re.search(r'^platforms\s*=\s*"([^"]+)"', path.read_text(encoding='utf-8'), re.M)
        cases[path.stem] = not match or system in match.group(1).split()
    require(any(cases.values()), 'no applicable cases')
    return cases


def validate_cases(result, cases):
    rows = result['cases']
    require(result['mode'] == 'normal', 'control run cannot qualify')
    require(len(rows) == len(cases) and {r['case'] for r in rows} == cases.keys(), 'incomplete inventory')
    for row in rows:
        key = row['case']
        skipped = row.get('skipped', False) or row['observed'] == 'skipped'
        require(skipped is not cases[key], f'unexpected applicability: {key}')
        if cases[key]:
            require(row['ok'] is True and row['observed'] == row['expected'], f'failed: {key}')


def read(path):
    return json.loads(path.read_text(encoding='utf-8-sig'))


def qualify(kind, directory, packages):
    target = packages['target']
    if kind == 'harness':
        path = directory / 'result.json'
        data = read(path)
        validate_cases(data, inventory(target['system']))
        require(data['package'] == target['version'], 'wrong functional version')
        require(data['binary_sha256'] == target['binary_sha256'], 'wrong functional binary')
        return [(path, data)]

    require(kind == 'upgrade', 'unknown job')
    paths = sorted(directory.glob('*/upgrade.json'))
    require({p.parent.name for p in paths} == LOSSES.keys(), 'expected all four rounds')
    results = []
    for path in paths:
        data = read(path)
        validate_round(path.parent.name, data)
        for key, role in [('from', 'previous'), ('to', 'target')]:
            require(data[key] == packages[role]['name'], 'wrong upgrade package')
            require(data[key + '_binary_sha256'] == packages[role]['binary_sha256'], 'wrong upgrade binary')
        results.append((path, data))
    return results


def main(kind):
    root = Path(os.environ['RUNNER_TEMP'])
    job = os.environ['HARNESS_JOB_STATUS']
    system = os.environ['HARNESS_SYSTEM']
    arch = os.environ['HARNESS_ARCH']
    roles = ['target']
    if system == 'linux' or kind == 'upgrade':
        roles.append('previous')
    packages = {}
    problems = []
    selected = json.loads(os.environ['HARNESS_MANIFEST'])[arch]
    for role in roles:
        try:
            evidence = read(root / f'official-{role}.json')
            require(evidence['arch'] == arch and evidence['system'] == system, 'wrong runner')
            require(evidence['role'] == role, 'wrong role')
            for key, value in selected[role].items():
                require(evidence[key] == value, f'wrong {key}')
            packages[role] = evidence
        except (OSError, ValueError, KeyError, TypeError) as error:
            problems.append(f'{role}: {error}')
            packages[role] = None

    directory = root / kind
    if job != 'success':
        problems.append(f'job status: {job}')
    if not problems:
        try:
            qualify(kind, directory, packages)
        except (OSError, ValueError, KeyError, TypeError) as error:
            problems.append(str(error))

    # Keep existing diagnostics even when a check failed or some rounds never ran.
    pattern = 'result.json' if kind == 'harness' else '*/upgrade.json'
    for path in directory.glob(pattern):
        try:
            data = read(path)
        except ValueError:
            continue
        if isinstance(data, dict):
            data['official'] = packages
            data['coverage_errors'] = problems
            path.write_text(json.dumps(data, indent=2) + '\n', encoding='utf-8')
    require(not problems, '; '.join(problems))
    print('verified', kind, arch, packages['target']['sha256'])


if __name__ == '__main__':
    main(sys.argv[1])
