"""Negative controls for official coverage."""
import json
import os
import tempfile
from unittest.mock import patch
import unittest
from pathlib import Path

import release_results as results


def round_data(name):
    lost = '' if name == 'keep' else name[5:]
    checks = []
    for key in sorted(results.CHECKS):
        wanted = key not in results.LOSSES[name]
        checks.append(dict(check=key, ok=wanted, expected_ok=wanted, detail='log: [RECOVER] candidates=0'))
    return {'from': 'old', 'to': 'new', 'from_binary_sha256': 'a', 'to_binary_sha256': 'b',
            'lost': lost, 'verdict': 'ok', 'checks': checks}


class CoverageTest(unittest.TestCase):
    def test_failed_linux_job_keeps_previous_and_rejects_missing_identity(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            directory = root / 'harness'
            directory.mkdir()
            report = directory / 'result.json'
            report.write_text('{"cases":[]}')
            roles = {'target': {'asset_id': 16}, 'previous': {'asset_id': 15}}
            env = dict(RUNNER_TEMP=folder, HARNESS_JOB_STATUS='failure', HARNESS_SYSTEM='linux',
                       HARNESS_ARCH='x86_64', HARNESS_MANIFEST=json.dumps({'x86_64': roles}))
            for role, entry in roles.items():
                record = dict(entry, role=role, system='linux', arch='x86_64')
                (root / f'official-{role}.json').write_text(json.dumps(record))
            with patch.dict(os.environ, env):
                with self.assertRaisesRegex(ValueError, 'job status: failure'):
                    results.main('harness')
                data = results.read(report)
                self.assertEqual(data['official']['previous']['asset_id'], 15)
                self.assertEqual(data['official']['target']['asset_id'], 16)
                self.assertTrue(data['coverage_errors'])
                os.environ['HARNESS_JOB_STATUS'] = 'success'
                roles['previous']['asset_id'] = 99
                os.environ['HARNESS_MANIFEST'] = json.dumps({'x86_64': roles})
                with self.assertRaisesRegex(ValueError, 'wrong asset_id'):
                    results.main('harness')
                self.assertIsNone(results.read(report)['official']['previous'])
                (root / 'official-previous.json').unlink()
                with self.assertRaisesRegex(ValueError, 'previous'):
                    results.main('harness')

    def test_early_failure_preserves_only_verified_identities(self):
        for system in ('linux', 'macos', 'windows'):
            for kind in ('harness', 'upgrade'):
                with self.subTest(system=system, kind=kind), tempfile.TemporaryDirectory() as folder:
                    root = Path(folder)
                    roles = {'target': {'asset_id': 16}, 'previous': {'asset_id': 15}}
                    env = dict(RUNNER_TEMP=folder, HARNESS_JOB_STATUS='failure', HARNESS_SYSTEM=system,
                               HARNESS_ARCH='aarch64', HARNESS_MANIFEST=json.dumps({'aarch64': roles}))
                    target = dict(roles['target'], role='target', system=system, arch='aarch64')
                    (root / 'official-target.json').write_text(json.dumps(target))
                    path = root / kind / ('result.json' if kind == 'harness' else 'incomplete/upgrade.json')
                    with patch.dict(os.environ, env), self.assertRaisesRegex(ValueError, 'job status: failure'):
                        results.main(kind)
                    self.assertTrue(path.is_file())
                    data = results.read(path)
                    self.assertEqual(data['verdict'], 'incomplete')
                    expected = {'target': target}
                    if system == 'linux' or kind == 'upgrade':
                        expected['previous'] = None
                    self.assertEqual(data['official'], expected)
                    self.assertIn('job status: failure', data['coverage_errors'])
                    self.assertNotIn(folder, json.dumps(data['coverage_errors']))
                    self.assertNotIn('checks', data)
                    self.assertNotIn('cases', data)
                    with self.assertRaises((KeyError, ValueError)):
                        results.qualify(kind, path.parents[0 if kind == 'harness' else 1], expected)

    def test_incomplete_inventory(self):
        active = dict(case='edit', ok=True, expected='saved', observed='saved')
        other = dict(case='portal', skipped=True, observed='skipped')
        cases = {'edit': True, 'portal': False}
        results.validate_cases(dict(mode='normal', cases=[active, other]), cases)
        for rows in ([active], [active, active], [dict(active, skipped=True), other],
                     [dict(active, ok=False), other], [dict(active, observed='skipped'), other]):
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                results.validate_cases(dict(mode='normal', cases=rows), cases)

    def test_skipped_duplicate_or_wrong_expectation(self):
        for name in results.LOSSES:
            for field in ('skipped', 'duplicate', 'expectation', 'missing'):
                data = round_data(name)
                checks = data['checks']
                if field == 'skipped':
                    checks[-1]['skipped'] = True
                elif field == 'duplicate':
                    checks[-1] = checks[0]
                elif field == 'expectation':
                    checks[0].update(ok=False, expected_ok=False)
                else:
                    checks.pop()
                with self.subTest(name=name, field=field), self.assertRaises(ValueError):
                    results.validate_round(name, data)

    def test_no_log_is_not_zero(self):
        data = round_data('lose-recover')
        for row in data['checks']:
            if row['check'] == 'recover-offered':
                row['detail'] = 'log: [RECOVER] candidates=not logged'
        with self.assertRaisesRegex(ValueError, 'zero recovery count'):
            results.validate_round('lose-recover', data)

    def test_four_distinct_rounds_bound_to_installation(self):
        packages = dict(previous=dict(name='old', binary_sha256='a'),
                        target=dict(name='new', binary_sha256='b'))
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for name in results.LOSSES:
                with self.assertRaisesRegex(ValueError, 'four rounds'):
                    results.qualify('upgrade', root, packages)
                (root / name).mkdir()
                (root / name / 'upgrade.json').write_text(json.dumps(round_data(name)))
            self.assertEqual(len(results.qualify('upgrade', root, packages)), 4)
            packages['target']['binary_sha256'] = 'a'
            with self.assertRaisesRegex(ValueError, 'wrong upgrade binary'):
                results.qualify('upgrade', root, packages)


if __name__ == '__main__':
    unittest.main()
