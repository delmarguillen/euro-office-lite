"""Offline Actions archive fixtures. The live editor and PNG audits have their own tests."""
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path, PurePosixPath, PureWindowsPath
from unittest.mock import patch

import release_matrix as matrix
from test_font_generation import EXES, sample
from test_font_journey import FONTS
from test_journey_macos import png
from test_release_results import round_data

SHA = 'a' * 40
LINUX_CASES = 77
FUNCTIONAL_CASES = 368
RENDER = png()
EXTRACTED = '/home/runner/work/_temp/harness/previous/data/usr/bin/euro-office-lite'


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data), encoding='utf-8-sig')


def index(base):
    info = matrix.read(base / 'run.json')
    artifacts, hashes = [], []
    for folder in base.iterdir():
        if not folder.is_dir():
            continue
        origin = dict(id=info['databaseId'], head_sha=info['headSha'])
        artifacts.append(dict(name=folder.name, digest='sha256:' + 'b'*64, workflow_run=origin))
        for item in folder.rglob('*'):
            if item.is_file():
                hashes.append(dict(name=item.relative_to(base).as_posix(), sha256=matrix.sha256_of(item),
                                   bytes=item.stat().st_size))
    write(base / 'artifacts.json', artifacts)
    write(base / 'hashes.json', hashes)


def export(folder):
    (folder / 'export.pdf').write_bytes(b'%PDF-1.7\n% fixture\n%%EOF\n')
    (folder / 'export.png').write_bytes(RENDER)
    return matrix.sha256_of(folder / 'export.pdf'), matrix.sha256_of(folder / 'export.png')


def run(system, number):
    names = ['select'] + (['selftest-windows'] if system == 'windows' else [])
    for arch in ('x86_64', 'aarch64'):
        names.extend([f'harness-{system} ({arch}, runner, target)', f'upgrade-{system} ({arch})'])
    return dict(databaseId=number, headSha=SHA, headBranch='test', event='workflow_dispatch', attempt=2,
                status='completed', conclusion='success', createdAt='2026-12-20T00:00:00Z',
                startedAt='2026-12-20T00:01:00Z', updatedAt='2026-12-20T00:02:00Z',
                url=f'https://github.com/{matrix.release_plan.REPO}/actions/runs/{number}',
                jobs=[dict(name=name, status='completed', conclusion='success') for name in names])


def pilot_reports(keep, number, packages, rows):
    system = packages['target']['system']
    path = PureWindowsPath('C:/work') if system == 'windows' else PurePosixPath('/work')
    header = dict(run=str(number), attempt='2', sha=SHA, round='keep', visual_review='pending')
    editors = {}
    for editor in matrix.EDITORS:
        (keep / 'journeys' / editor).mkdir(parents=True)
        stages = [dict(step=r['stage'], outcome='passed', expected=r['expected'], seconds=1)
                  for r in rows if r['group'] == 'journey' and r['editor'] == editor]
        stages[0]['path'] = str(path / editor / (editor + '-12345678.' + editor))
        stages[-2]['path'] = str(path / editor / 'export.pdf')
        stages[-2]['sha256'], stages[-2]['render'] = export(keep / 'journeys' / editor)
        editors[editor] = dict(token='12345678', stages=stages)
    write(keep / 'journeys/results.json', dict(header, packages=packages, editors=editors, source='upgrade',
                                               installed_exe=packages['target']['path'], format_version=2))
    folder = keep / 'f1'
    folder.mkdir()
    report = dict(header, token='ab12cd34')
    doc = folder / 'carlito-ab12cd34.docx'
    matrix.font_journey.fixture(doc, report['token'])
    for role, launch, pid in [('previous', 'open', 31), ('target', 'reopen', 51)]:
        pkg = packages[role]
        _, cache = sample(system, pkg['version'])
        cache.update(arch=pkg['arch'], pid=pid, lock_pid=pid)
        report[role] = dict(package=pkg, cache=cache, pid=pid, binary_sha256=pkg['binary_sha256'],
                            path=str(path / doc.name), sha256=matrix.sha256_of(doc), step='close',
                            outcome='passed', seconds=1, exit=0)
        (folder / (launch + '.pid')).write_text(str(pid))
        (folder / (launch + '.status')).write_text('0')
    report['first'] = dict(pid=41, cache=dict(cache, pid=41, lock_pid=41), step='generation',
                           binary_sha256=pkg['binary_sha256'], outcome='passed', seconds=1)
    (folder / 'export.fonts').write_text(FONTS)
    pdf, render = export(folder)
    report['target'].update(screenshot='observed', fonts=FONTS, pdf=pdf, render=render)
    write(folder / 'results.json', report)


def archive(root, system, number):
    base = root / system
    write(base / 'run.json', run(system, number))
    manifest = {}
    for i, arch in enumerate(('x86_64', 'aarch64')):
        manifest[arch] = {}
        for j, (role, tag) in enumerate(matrix.TAGS.items()):
            asset = number * 10 + i * 2 + j
            manifest[arch][role] = dict(repo=matrix.release_plan.REPO, tag=tag, size=100,
                                        name=matrix.release_plan.filename(system, arch, tag),
                                        release_id=15+j, asset_id=asset, sha256=f'{asset:064x}')
    cases = matrix.results.inventory(system)
    for arch, pair in manifest.items():
        pilot = base / f'pilot-{system}-{arch}-{number}-2'
        keep = pilot / 'upgrade/keep'
        write(pilot / 'pilot-manifest.json', manifest)
        packages = {}
        for role, entry in pair.items():
            packages[role] = dict(entry, role=role, arch=arch, system=system, version=entry['tag'][1:],
                                  path=EXES[system], binary_sha256=f"{1000 + entry['asset_id']:064x}",
                                  signature='Developer ID' if system == 'macos' else 'not required')
            write(pilot / f'official-{role}.json', packages[role])
        rows = matrix.expected(system, arch, cases)
        active = [dict(case=r['stage'], expected=r['expected'], observed=r['expected'], seconds=1, ok=True)
                  for r in rows if r['group'] == 'functional']
        skipped = [dict(case=k, observed='skipped', skipped=True) for k, applies in cases.items() if not applies]
        target = packages['target']
        write(base / f'harness-{system}-{arch}-result-2/result.json',
              dict(mode='normal', date='2026-12-19T18:01:30-06:00', package=target['version'],
                   binary_sha256=target['binary_sha256'],
                   official=(dict(packages, previous=dict(packages['previous'], path=EXTRACTED))
                             if system == 'linux' else dict(target=target)),
                   coverage_errors=[], cases=active+skipped))
        for name in matrix.results.LOSSES:
            data = round_data(name)
            data.update(official=packages, date='2026-12-20T00:01:30Z', coverage_errors=[], seconds=10,
                        from_id='org.euro-office.lite',
                        to_id='org.euro-office.lite')
            for key, role in [('from', 'previous'), ('to', 'target')]:
                data[key] = packages[role]['name']
                data[key + '_binary_sha256'] = packages[role]['binary_sha256']
            if name == 'keep':
                next(c for c in data['checks'] if c['check'] == 'started')['detail'] = 'pid 41'
                write(keep / 'upgrade.json', data)
            write(base / f'upgrade-{system}-{arch}-result-2' / name / 'upgrade.json', data)
        log = 'disk ejected\n' if system == 'macos' else ''
        log += ''.join(f'OK {key}: {reason}\n' for key, reason in matrix.controls(system).items())
        (pilot / 'pilot-controls.log').write_text(log, encoding='utf-16' if system == 'windows' else 'utf-8')
        pilot_reports(keep, number, packages, rows)
    index(base)


class ReleaseMatrixTest(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.base = self.root / 'linux'
        self.keep = self.base / 'pilot-linux-x86_64-1-2/upgrade/keep'
        self.round = self.base / 'upgrade-linux-x86_64-result-2/lose-setting/upgrade.json'
        for name in ('audit', 'screenshot_digest'):
            stub = patch.object(matrix.journey, name, return_value='observed')
            self.addCleanup(stub.stop)
            stub.start()

        replay = patch.object(matrix, 'replay_pdf', create=True)
        self.addCleanup(replay.stop)
        replay.start()
        self.replay = replay

    def test_no_credit_for_unindexed_controls_or_legacy_inventory(self):
        archive(self.root, 'linux', 1)
        path = self.base / 'hashes.json'
        hashes = matrix.read(path, list)
        write(path, [r for r in hashes if not r['name'].endswith('/pilot-controls.log')])
        self.assertEqual(matrix.aggregate(self.root)['summary']['groups']['control']['passed'], 0)
        path.rename(self.base / 'hashes.txt')
        self.assertIn('legacy inventory requires verified hashes.json',
                      matrix.aggregate(self.root)['summary']['reasons'])

    @unittest.skipUnless(shutil.which('pdftotext'), 'needs Poppler')
    def test_page_less_pdf_is_rejected_without_replacing_render(self):
        self.replay.stop()
        archive(self.root, 'linux', 1)
        folder = self.keep / 'f1'
        data = matrix.aggregate(self.root)
        self.assertIn('PDF replay failed', data['summary']['reasons'])
        self.assertEqual((folder / 'export.png').read_bytes(), RENDER)
        self.assertEqual(data['summary']['groups']['f1']['passed'], 0)
        self.assertEqual(data['summary']['groups']['journey']['passed'], 0)

    def test_later_job_failure_does_not_erase_keep(self):
        archive(self.root, 'linux', 1)
        info = run('linux', 1)
        info['conclusion'] = info['jobs'][2]['conclusion'] = 'failure'
        write(self.base / 'run.json', info)
        for path in (self.keep / 'upgrade.json', self.base / 'upgrade-linux-x86_64-result-2/keep/upgrade.json'):
            write(path, dict(matrix.read(path), coverage_errors=['job status: failure']))
        index(self.base)
        data = matrix.aggregate(self.root)
        row = next(r for r in data['rows'] if r['group'] == 'upgrade' and r['stage'] == 'keep'
                   and r['system'] == 'linux' and r['arch'] == 'x86_64')
        self.assertEqual((row['decision'], row['credited'], row['seconds']), ('passed', False, 10))
        self.assertFalse(data['summary']['automated_complete'])

    def test_six_scopes_and_pending_visual_review(self):
        for number, system in enumerate(('linux', 'windows', 'macos'), 1):
            archive(self.root, system, number)
        data = matrix.aggregate(self.root, SHA)
        self.assertTrue(data['summary']['automated_complete'], [r for r in data['rows'] if r['decision'] != 'passed'][:1])
        self.assertEqual(data['summary']['visual_review'], 'pending')
        self.assertEqual(data['runs']['linux']['wall_seconds'], 60)
        self.assertEqual(len(data['rows']), FUNCTIONAL_CASES + 24 + 108 + 162 + 18)
        for group, n in [('functional', FUNCTIONAL_CASES), ('upgrade', 24), ('control', 108), ('journey', 18), ('f1', 6)]:
            self.assertEqual(data['summary']['groups'][group], dict(expected=n, passed=n))
        self.assertFalse(matrix.aggregate(self.root, 'f'*40)['summary']['automated_complete'])

    def test_platform_drift_blocks_matching_reports_even_if_total_is_unchanged(self):
        inventory = matrix.results.inventory

        def shifted(system):
            cases = inventory(system)
            cases['xlsx-table-header'] = system == 'linux'
            return cases

        with patch.object(matrix.results, 'inventory', shifted):
            for number, system in enumerate(('linux', 'windows', 'macos'), 1):
                archive(self.root, system, number)
            data = matrix.aggregate(self.root, SHA)

        self.assertEqual(data['summary']['groups']['functional']['expected'], FUNCTIONAL_CASES)
        self.assertEqual(data['summary']['errors'], ['functional inventory changed'])
        self.assertFalse(data['summary']['automated_complete'])
        self.assertFalse(any(row['credited'] for row in data['rows']))

    def test_missing_round_does_not_use_previous_attempt(self):
        archive(self.root, 'linux', 1)
        write(self.base / 'upgrade-linux-x86_64-result-1/lose-setting/upgrade.json', matrix.read(self.round))
        self.round.unlink()
        data = matrix.aggregate(self.root)
        row = next(r for r in data['rows'] if r.get('source') == self.round.relative_to(self.root).as_posix())
        self.assertEqual((row['decision'], row['reason']), ('omitted', 'missing evidence file'))
        self.assertEqual(data['summary']['groups']['upgrade']['passed'], 7)
        # A job that never reached this round has neither a file nor an index entry.
        index(self.base)
        data = matrix.aggregate(self.root)
        row = next(r for r in data['rows'] if r.get('source') == self.round.relative_to(self.root).as_posix())
        self.assertEqual((row['decision'], row['reason']), ('omitted', 'missing evidence file'))

    def test_early_upgrade_diagnostic_has_no_round_credit(self):
        archive(self.root, 'linux', 1)
        base = self.base / 'upgrade-linux-x86_64-result-2'
        for path in base.glob('*/upgrade.json'):
            path.unlink()
        write(base / 'incomplete/upgrade.json', dict(verdict='incomplete', coverage_errors=['job status: failure']))
        index(self.base)
        data = matrix.aggregate(self.root)
        rows = [r for r in data['rows'] if r['system'] == 'linux' and r['arch'] == 'x86_64']
        self.assertEqual(sum(r['credited'] for r in rows if r['group'] == 'functional'), LINUX_CASES)
        self.assertTrue(all(r['decision'] == 'blocked' and not r['credited']
                            for r in rows if r['group'] == 'upgrade'))
        self.assertFalse(data['summary']['automated_complete'])

    def test_early_upgrade_without_target_preserves_observations_without_credit(self):
        archive(self.root, 'linux', 1)
        pilot = self.keep.parent.parent
        (pilot / 'official-target.json').unlink()
        previous = matrix.read(pilot / 'official-previous.json')
        base = self.base / 'upgrade-linux-x86_64-result-2'
        for path in base.glob('*/upgrade.json'):
            path.unlink()
        write(base / 'incomplete/upgrade.json',
              dict(verdict='incomplete', coverage_errors=['job status: failure'],
                   official=dict(previous=previous, target=None)))
        index(self.base)
        data = matrix.aggregate(self.root)
        rows = [r for r in data['rows'] if r['system'] == 'linux' and r['arch'] == 'x86_64']
        self.assertFalse(any(r['credited'] for r in rows))
        self.assertTrue(all(r['observed'] == r['expected'] and r['seconds'] == 1
                            for r in rows if r['group'] == 'functional'))
        for row in rows:
            if row['group'] == 'upgrade':
                self.assertEqual(row['decision'], 'blocked')
                self.assertEqual(row['verified_roles'], {'previous': previous['binary_sha256']})

    def test_duplicate_report(self):
        archive(self.root, 'linux', 1)
        write(self.round.parent.parent / 'copy/upgrade.json', matrix.read(self.round))
        rows = matrix.aggregate(self.root)['rows']
        self.assertTrue(all(r['reason'] == 'duplicate or unexpected JSON evidence'
                            for r in rows if r['system'] == 'linux' and r['arch'] == 'x86_64'))

    def test_cancelled_job_or_run_vetoes_without_erasing_complete_files(self):
        archive(self.root, 'linux', 1)
        for cancel_run in (False, True):
            info = run('linux', 1)
            cancelled = info if cancel_run else info['jobs'][1]
            cancelled['conclusion'] = 'cancelled'
            write(self.base / 'run.json', info)
            data = matrix.aggregate(self.root)
            self.assertEqual(data['runs']['linux']['attempt'], 2)
            self.assertTrue(data['summary']['errors'])
            self.assertTrue(all(r['decision'] == 'passed' for r in data['rows'] if r['system'] == 'linux'))
            self.assertEqual(data['summary']['groups']['functional']['passed'], 2 * LINUX_CASES if cancel_run else LINUX_CASES)

    def test_cli_requires_one_unambiguous_revision_source(self):
        heads = self.root / 'expected.json'
        write(heads, dict(linux=SHA, windows=SHA, macos=SHA))
        flag = '--reviewed-heads'
        for args in ([], ['--sha', SHA, '--sha', 'b' * 40], [flag, 'other.json', flag, heads],
                     ['--sha', SHA, flag, heads]):
            with self.subTest(args=args):
                command = [sys.executable, '-B', matrix.__file__, self.root, *args]
                result = subprocess.run(command, capture_output=True, timeout=10)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stdout, b'')

    def test_mixed_heads_require_exact_reviewed_inventory(self):
        for number, system in enumerate(('linux', 'windows', 'macos'), 1):
            archive(self.root, system, number)
        other = 'b' * 40
        base = self.root / 'macos'
        for file in [base / 'run.json', *base.rglob('results.json')]:
            file.write_text(file.read_text(encoding='utf-8-sig').replace(SHA, other))
        index(base)
        self.assertFalse(matrix.aggregate(self.root)['summary']['automated_complete'])
        self.assertFalse(matrix.aggregate(self.root, SHA)['summary']['automated_complete'])
        heads = dict(linux=SHA, windows=SHA, macos=other)
        approved = matrix.aggregate(self.root, reviewed_heads=heads)
        self.assertTrue(approved['summary']['automated_complete'])
        self.assertEqual(approved['reviewed_heads'], heads)
        self.assertEqual({r['sha'] for r in approved['rows'] if r['system'] == 'macos'}, {other})
        for wrong in ({}, dict(linux=SHA), dict(heads, linux=other), dict(heads, extra=other)):
            with self.subTest(wrong=wrong):
                self.assertFalse(matrix.aggregate(self.root, reviewed_heads=wrong)['summary']['automated_complete'])
        self.assertFalse(matrix.aggregate(self.root, SHA, reviewed_heads=heads)['summary']['automated_complete'])

    def test_round_requires_timestamp_with_offset(self):
        archive(self.root, 'linux', 1)
        data = matrix.read(self.round)
        del data['date']
        for value in (None, '2026-12-20T00:01:40'):
            with self.subTest(value=value):
                write(self.round, data if value is None else dict(data, date=value))
                index(self.base)
                self.assertEqual(matrix.aggregate(self.root)['summary']['groups']['upgrade']['passed'], 7)

    def test_missing_control_keeps_other_observations(self):
        archive(self.root, 'linux', 1)
        log = self.keep.parent.parent / 'pilot-controls.log'
        log.write_text(''.join(line for line in log.read_text().splitlines(True)
                               if not line.startswith('OK docx lost edit: ')))
        index(self.base)
        data = matrix.aggregate(self.root)
        self.assertEqual(data['summary']['groups']['control']['passed'], 35)
        controls = {r['stage']: r for r in data['rows'] if r['system'] == 'linux'
                    and r['arch'] == 'x86_64' and r['group'] == 'control'}
        self.assertEqual(controls['docx lost edit']['decision'], 'omitted')
        self.assertEqual(controls['wrong file']['observed'], 'different document path')

    def test_duplicate_control_and_cross_attempt_f1(self):
        archive(self.root, 'linux', 1)
        pilot = self.base / 'pilot-linux-x86_64-1-2'
        log = pilot / 'pilot-controls.log'
        log.write_text(log.read_text() + 'OK missing: missing or duplicate stage\n')
        path = pilot / 'upgrade/keep/f1/results.json'
        write(path, dict(matrix.read(path), attempt='1'))
        index(self.base)
        data = matrix.aggregate(self.root)
        reasons = {r['reason'] for r in data['rows'] if r['system'] == 'linux' and r['arch'] == 'x86_64'}
        self.assertEqual(reasons, {None, 'duplicate key or observation', 'wrong pilot run or review'})

    def test_failed_editor_keeps_other_timings_and_skipped_stages(self):
        archive(self.root, 'linux', 1)
        info = run('linux', 1)
        info['conclusion'] = info['jobs'][2]['conclusion'] = 'failure'
        write(self.base / 'run.json', info)
        path = self.keep / 'journeys/results.json'
        report = matrix.read(path)
        stages = report['editors']['xlsx']['stages']
        stages[2].update(outcome='failed', seconds=2.5)
        for stage in stages[3:] + report['editors']['pptx']['stages']:
            for field in ('seconds', 'path', 'render', 'sha256'):
                stage.pop(field, None)
            stage['outcome'] = 'not-run'
        write(path, report)
        index(self.base)
        data = matrix.aggregate(self.root)
        self.assertIn('upgrade-linux x86_64 unsuccessful or incomplete', data['summary']['errors'])
        self.assertEqual(data['summary']['groups']['functional']['passed'], 2 * LINUX_CASES)
        self.assertEqual(data['summary']['groups']['journey']['passed'], 3)
        details = {(r['editor'], r['stage']): (r['observed'], r['seconds'], r['decision'])
                   for r in data['rows'] if r['system'] == 'linux' and r['arch'] == 'x86_64'
                   and r['group'] == 'journey'}
        self.assertEqual(details['docx', 'finish'], ('passed', 1, 'passed'))
        self.assertEqual(details['xlsx', 'input'], ('passed', 1, 'passed'))
        self.assertEqual(details['xlsx', 'edit'], ('failed', 2.5, 'failed'))
        self.assertEqual(details['xlsx', 'export'], ('not-run', None, 'omitted'))
        self.assertEqual(details['pptx', 'input'], ('not-run', None, 'omitted'))

    def test_only_previous_linux_functional_binary_is_extracted(self):
        archive(self.root, 'linux', 1)
        file = self.base / 'harness-linux-x86_64-result-2/result.json'
        self.assertEqual(matrix.aggregate(self.root)['summary']['groups']['functional']['passed'], 2 * LINUX_CASES)
        original = matrix.read(file)
        for role, change in [('previous', dict(path=EXES['linux'])), ('target', dict(path=EXTRACTED)),
                             ('previous', dict(path='/other/../' + EXTRACTED.lstrip('/'))),
                             ('previous', dict(binary_sha256='f' * 64))]:
            with self.subTest(role=role, change=change):
                item = dict(original['official'][role], **change)
                write(file, dict(original, official=dict(original['official'], **{role: item})))
                index(self.base)
                self.assertEqual(matrix.aggregate(self.root)['summary']['groups']['functional']['passed'], LINUX_CASES)

    def test_application_identity_on_every_system(self):
        for number, system in enumerate(('linux', 'windows', 'macos'), 1):
            base = self.root / system
            archive(self.root, system, number)
            for arch, field in [('x86_64', 'from_id'), ('aarch64', 'to_id')]:
                path = base / f'upgrade-{system}-{arch}-result-2/lose-setting/upgrade.json'
                write(path, dict(matrix.read(path), **{field: 'wrong'}))
            index(base)
        data = matrix.aggregate(self.root)
        self.assertEqual(data['summary']['reasons']['wrong upgrade application ID'], 6)

    def test_wrong_run_wrong_hash_and_out_of_window(self):
        archive(self.root, 'linux', 1)
        functional = self.base / 'harness-linux-x86_64-result-2/result.json'
        write(functional, dict(matrix.read(functional), date='2026-12-21T00:01:30Z'))
        index(self.base)
        write(self.round, dict(matrix.read(self.round), seconds=11))
        listing = self.base / 'artifacts.json'
        artifacts = matrix.read(listing, list)
        next(a for a in artifacts if a['name'].startswith('pilot-linux-aarch64'))['workflow_run']['id'] = 42
        write(listing, artifacts)
        reasons = matrix.aggregate(self.root)['summary']['reasons']
        self.assertEqual(reasons['report date outside run'], LINUX_CASES)
        self.assertEqual(reasons['wrong file size or digest'], 1)
        self.assertIn('wrong artifact origin or digest', reasons)

    def test_corrupt_exports_despite_recomputed_hashes(self):
        archive(self.root, 'linux', 1)
        for ext, raw, reason in [('pdf', b'pdf', 'invalid PDF signature'),
                                 ('pdf', b'%PDF-1.7\n', 'invalid PDF ending'),
                                 ('png', b'png', 'invalid PNG render'),
                                 ('png', RENDER[:-12], 'invalid PNG render')]:
            for group in ('journeys', 'f1'):
                path = self.keep / group / 'results.json'
                report = matrix.read(path)
                folder = path.parent / 'docx' if group == 'journeys' else path.parent
                item = report['editors']['docx']['stages'][-2] if group == 'journeys' else report['target']
                pdf = 'sha256' if group == 'journeys' else 'pdf'
                item[pdf], item['render'] = export(folder)
                file = folder / ('export.' + ext)
                file.write_bytes(raw)
                item[pdf if ext == 'pdf' else 'render'] = matrix.sha256_of(file)
                write(path, report)
            index(self.base)
            data = matrix.aggregate(self.root)
            with self.subTest(ext=ext, length=len(raw)):
                for label in ('journey', 'f1'):
                    self.assertTrue(any(r['reason'] == reason for r in data['rows'] if r['group'] == label))


if __name__ == '__main__':
    unittest.main()
