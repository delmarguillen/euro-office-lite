"""Check the native Linux selection and keep evidence without installing anything."""
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import journey
import journey_controls
from fetch_release import sha256_of
from release_results import CHECKS


class JourneyArchTest(unittest.TestCase):
    def setUp(self):
        major = int(journey.TAGS['target'][1:].split('.')[0])
        self.other_target = f'v{major + 1}.0.0-alpha'
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.manifest = {}
        for index, (arch, deb) in enumerate([('x86_64', 'amd64'), ('aarch64', 'arm64')]):
            self.manifest[arch] = {}
            for number, (role, tag) in enumerate(journey.TAGS.items(), 15):
                version = tag[1:]
                path = self.root / f'Euro-Office-Lite_{version}_{deb}.deb'
                path.write_bytes(path.name.encode())
                self.manifest[arch][role] = dict(
                    repo='delmarguillen/euro-office-lite', tag='v' + version, name=path.name,
                    release_id=number, asset_id=10 * number + index,
                    size=path.stat().st_size, sha256=sha256_of(path))
        env = dict(HARNESS_MODE='release', HARNESS_ARCH='aarch64', RUNNER_TEMP=folder.name,
                   HARNESS_PREVIOUS=journey.TAGS['previous'], HARNESS_RELEASE=journey.TAGS['target'],
                   HARNESS_MANIFEST=json.dumps(self.manifest))
        for change in (patch.dict(os.environ, env), patch('journey.sys.platform', 'linux')):
            change.start()
            self.addCleanup(change.stop)
        uname = patch('journey.os.uname', create=True)
        self.host = uname.start().return_value
        self.addCleanup(uname.stop)
        self.host.machine = 'aarch64'

    def package(self, arch, role):
        return self.root / self.manifest[arch][role]['name']

    def records(self, arch, wrong_role=None):
        checks = [dict(check=key, ok=True, expected_ok=True) for key in sorted(CHECKS)]
        result = dict(lost='', verdict='ok', checks=checks)
        packages = {}
        for role, key, digest in [('previous', 'from', 'a' * 64), ('target', 'to', 'b' * 64)]:
            entry = self.manifest[arch][role]
            record = dict(entry, role=role, system='linux', version=entry['tag'][1:],
                          arch=arch, path='/usr/bin/euro-office-lite', binary_sha256=digest)
            if role == wrong_role:
                record['arch'] = 'x86_64' if arch == 'aarch64' else 'aarch64'
            packages[role] = record
            (self.root / f'official-{role}.json').write_text(json.dumps(record))
            result[key] = entry['name']
            result[key + '_binary_sha256'] = digest
        (self.root / 'upgrade.json').write_text(json.dumps(result))
        return result, packages

    def keep(self, arch, wrong_role=None):
        _, packages = self.records(arch, wrong_role)
        with patch('journey.sha256_of', return_value='b' * 64):
            self.assertEqual(journey.verify_keep(self.root), packages)

    def test_native_packages_and_keep(self):
        for arch in self.manifest:
            with self.subTest(arch=arch):
                self.host.machine = os.environ['HARNESS_ARCH'] = arch
                journey.preflight(self.package(arch, 'previous'), self.package(arch, 'target'))
                self.keep(arch)

    def test_mixed_and_unknown_architectures(self):
        for host, arch in [('aarch64', 'x86_64'), ('x86_64', 'aarch64'), ('riscv64', 'riscv64')]:
            self.host.machine = host
            os.environ['HARNESS_ARCH'] = arch
            with self.subTest(host=host, arch=arch), self.assertRaisesRegex(ValueError, 'native Linux'):
                journey.selection()

    def test_wrong_mode_or_release(self):
        for key, value in [('HARNESS_MODE', 'build'), ('HARNESS_PREVIOUS', journey.TAGS['target']),
                           ('HARNESS_RELEASE', self.other_target)]:
            with self.subTest(key=key), patch.dict(os.environ, {key: value}), self.assertRaises(ValueError):
                journey.selection()

    def test_mixed_deb_and_manifest(self):
        previous = self.package('aarch64', 'previous')
        with self.assertRaisesRegex(ValueError, 'package name'):
            journey.preflight(previous, self.package('x86_64', 'target'))
        self.manifest['aarch64']['target'] = self.manifest['x86_64']['target']
        os.environ['HARNESS_MANIFEST'] = json.dumps(self.manifest)
        with self.assertRaisesRegex(ValueError, 'arm64.deb'):
            journey.selection()

    def test_wrong_keep_architecture(self):
        for role in ('previous', 'target'):
            with self.subTest(role=role), self.assertRaisesRegex(ValueError, 'wrong upgrade identity'):
                self.keep('aarch64', wrong_role=role)

    def test_replay_rejects_x64_archive_for_arm64_but_allows_local_replay(self):
        result, packages = self.records('x86_64')
        previous = self.package('x86_64', 'previous')
        target = self.package('x86_64', 'target')
        directory = self.root / 'journeys'
        directory.mkdir()
        (directory / 'results.json').write_text(json.dumps(dict(packages=packages)))
        with self.assertRaisesRegex(ValueError, 'wrong replay architecture'):
            journey_controls.controls(self.root, previous, target, self.root)
        with patch.dict(os.environ, {}, clear=True):
            journey_controls.verify_replay(result, packages, previous, target, local=True)

    def test_replay_rejects_stripped_official_record(self):
        _, packages = self.records('aarch64')
        previous = self.package('aarch64', 'previous')
        target = self.package('aarch64', 'target')
        directory = self.root / 'journeys'
        directory.mkdir()
        for run in ('123', None):
            report = dict(packages=packages)
            if run:
                report['run'] = run
            (directory / 'results.json').write_text(json.dumps(report))
            with self.subTest(run=run), self.assertRaisesRegex(ValueError, 'wrong official packages'):
                journey_controls.controls(self.root, previous, target, self.root)

    def test_replay_binds_both_packages_to_keep(self):
        result, packages = self.records('aarch64')
        files = self.package('aarch64', 'previous'), self.package('aarch64', 'target')
        for key in ('from', 'to'):
            with self.subTest(key=key):
                with self.assertRaisesRegex(ValueError, 'wrong keep package'):
                    journey_controls.verify_replay({**result, key: 'other.deb'}, packages, *files)
                with self.assertRaisesRegex(ValueError, 'wrong keep binary'):
                    altered = {**result, key + '_binary_sha256': 'c' * 64}
                    journey_controls.verify_replay(altered, packages, *files)

    def test_replay_requires_complete_official_evidence(self):
        result, packages = self.records('aarch64')
        files = self.package('aarch64', 'previous'), self.package('aarch64', 'target')
        enriched = dict(result, official=packages, coverage_errors=[])
        journey_controls.verify_replay(enriched, packages, *files)
        other = dict(packages, previous=dict(packages['previous'], asset_id=42))
        for invalid, reason in [
            (dict(enriched, official=other), 'official packages'),
            (dict(enriched, coverage_errors=['failed']), 'official coverage'),
            (dict(result, official=packages), 'official coverage'),
            (dict(result, coverage_errors=[]), 'official packages'),
        ]:
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                journey_controls.verify_replay(invalid, packages, *files)


if __name__ == '__main__':
    unittest.main()
