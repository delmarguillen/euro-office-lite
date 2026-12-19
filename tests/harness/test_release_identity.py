"""Offline checks of installed package identity, without launching an application."""
import json
import os
import struct
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import release_identity as identity


def image(system, arch):
    arm = arch == 'aarch64'
    data = bytearray(128)
    if system == 'linux':
        data[:6] = b'\x7fELF\x02\x01'
        struct.pack_into('<H', data, 18, 183 if arm else 62)
    elif system == 'macos':
        struct.pack_into('<II', data, 0, 0xfeedfacf, 0x100000c if arm else 0x1000007)
    else:
        data[:2] = b'MZ'
        struct.pack_into('<I', data, 60, 64)
        struct.pack_into('<4sH', data, 64, b'PE\0\0', 0xaa64 if arm else 0x8664)
    return data


class IdentityTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.file = Path(folder.name) / 'app'
        self.file.write_bytes(image('linux', 'x86_64'))
        self.version = '0.18.16-alpha'
        self.sha = identity.sha256_of(self.file)
        self.entry = dict(tag='v' + self.version, name='app', size=128, sha256=self.sha)

    def test_formats_and_architectures(self):
        for system in ('linux', 'macos', 'windows'):
            for arch in ('x86_64', 'aarch64'):
                with self.subTest(system=system, arch=arch):
                    self.file.write_bytes(image(system, arch))
                    self.assertEqual(identity.machine(self.file, system), arch)

    def test_wrong_package(self):
        identity.verify_package(self.file, self.entry)
        for change in (dict(size=129), dict(name='old'), dict(sha256='0'*64)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                identity.verify_package(self.file, dict(self.entry, **change))

    def test_wrong_installation(self):
        def check(arch='x86_64', version=self.version, digest=self.sha):
            identity.verify_binary(self.file, 'linux', arch, version, self.entry, digest)
        check()
        with self.assertRaisesRegex(ValueError, 'architecture'):
            check(arch='aarch64')
        with self.assertRaisesRegex(ValueError, 'version'):
            check(version='0.18.15-alpha')
        with self.assertRaisesRegex(ValueError, 'differs from package'):
            check(digest='')
        self.file.write_bytes(self.file.read_bytes() + b'changed')
        with self.assertRaisesRegex(ValueError, 'differs from package'):
            check()

    def test_runner_and_requested_tag(self):
        env = dict(HARNESS_ARCH='x86_64', HARNESS_RELEASE='v0.18.15-alpha',
                   HARNESS_MANIFEST=json.dumps({'x86_64': {'target': self.entry}}))
        with patch.dict(os.environ, env, clear=True):
            for host, reason in [('arm64', 'runner'), ('AMD64', 'manifest')]:
                with patch('platform.machine', return_value=host), self.assertRaisesRegex(ValueError, reason):
                    identity.main('windows', 'target', str(self.file))

    def test_missing_extractor(self):
        with patch('subprocess.run', side_effect=FileNotFoundError('7z')):
            with self.assertRaises(FileNotFoundError):
                identity.nsis_binary_sha256(self.file, 'aarch64')

    def test_nsis_payload_is_native(self):
        def extract(args, **kwargs):
            folder = Path(args[3][2:])
            (folder / args[4]).write_bytes(image('windows', 'x86_64'))

        with patch('subprocess.run', side_effect=extract):
            with self.assertRaisesRegex(ValueError, 'NSIS executable architecture'):
                identity.nsis_binary_sha256(self.file, 'aarch64')

    def test_literal_codesign_requirement(self):
        bundle = self.file.parent / 'Euro Office Lite.app'
        binary = bundle / 'Contents' / 'MacOS' / 'euro-office-lite'
        binary.parent.mkdir(parents=True)
        binary.write_bytes(image('macos', 'x86_64'))
        requirement = ('=anchor apple generic and identifier "org.euro-office.lite" '
                       'and certificate leaf[field.1.2.840.113635.100.6.1.13] exists')
        with patch('subprocess.run') as run:
            identity.verify_binary(binary, 'macos', 'x86_64', self.version,
                                   self.entry, identity.sha256_of(binary))
        run.assert_called_once_with(
            ['codesign', '--verify', '--deep', '--strict', '-R', requirement, str(bundle)],
            check=True)

    def test_invalid_signature(self):
        self.file.write_bytes(image('macos', 'aarch64'))
        with patch('subprocess.run', side_effect=subprocess.CalledProcessError(1, 'codesign')):
            with self.assertRaises(subprocess.CalledProcessError):
                identity.verify_binary(self.file, 'macos', 'aarch64', self.version,
                                       self.entry, identity.sha256_of(self.file))


if __name__ == '__main__':
    unittest.main()
