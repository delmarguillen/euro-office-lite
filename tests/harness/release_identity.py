"""Check the published installer before use and its installed executable before launch."""
import json
import os
import platform
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

from fetch_release import sha256_of


def require(ok, message):
    if not ok:
        raise ValueError(message)


def machine(path, system):
    with path.open('rb') as source:
        header = source.read(64)
        if system == 'linux':
            require(header.startswith(b'\x7fELF\x02\x01'), 'expected a 64-bit little-endian ELF')
            code, = struct.unpack_from('<H', header, 18)
            return {62: 'x86_64', 183: 'aarch64'}.get(code)
        if system == 'macos':
            require(header.startswith(b'\xcf\xfa\xed\xfe'), 'expected a thin 64-bit Mach-O')
            code, = struct.unpack_from('<I', header, 4)
            return {0x1000007: 'x86_64', 0x100000c: 'aarch64'}.get(code)
        require(system == 'windows' and header.startswith(b'MZ'), 'expected a PE executable')
        offset, = struct.unpack_from('<I', header, 60)
        source.seek(offset)
        signature, code = struct.unpack('<4sH', source.read(6))
        require(signature == b'PE\0\0', 'bad PE signature')
        return {0x8664: 'x86_64', 0xaa64: 'aarch64'}.get(code)


def nsis_binary_sha256(package, arch):
    with tempfile.TemporaryDirectory() as folder:
        name = 'euro-office-lite.exe'
        subprocess.run(['7z', 'e', str(package), '-o' + folder, name, '-y'],
                       check=True, stdout=subprocess.DEVNULL)
        binary = Path(folder) / name
        require(machine(binary, 'windows') == arch, 'wrong NSIS executable architecture')
        return sha256_of(binary)


def verify_package(package, entry):
    require(package.name == entry['name'], 'unexpected package name')
    require(package.stat().st_size == entry['size'], 'unexpected package size')
    require(sha256_of(package) == entry['sha256'], 'unexpected package digest')


def verify_binary(binary, system, arch, version, entry, expected):
    require(version == entry['tag'][1:], 'installed version differs from release')
    require(machine(binary, system) == arch, 'wrong executable architecture')
    require(expected and sha256_of(binary) == expected, 'executable differs from package')
    if system == 'macos':
        bundle = binary.parents[2]
        subprocess.run(['codesign', '--verify', '--deep', '--strict', '-R',
                        '=anchor apple generic and identifier "org.euro-office.lite" '
                        'and certificate leaf[field.1.2.840.113635.100.6.1.13] exists',
                        str(bundle)], check=True)


def main(system, role, package, *installed):
    arch = os.environ['HARNESS_ARCH']
    host = platform.machine().lower()
    if system == 'windows' and os.environ.get('RUNNER_ARCH'):
        # Python itself can be emulated on a native Windows ARM runner.
        host = {'X64': 'amd64', 'ARM64': 'arm64'}[os.environ['RUNNER_ARCH']]
    native = {'amd64': 'x86_64', 'arm64': 'aarch64'}.get(host, host)
    require(native == arch, 'runner architecture differs from selection')
    entry = json.loads(os.environ['HARNESS_MANIFEST'])[arch][role]
    tag = os.environ['HARNESS_PREVIOUS' if role == 'previous' else 'HARNESS_RELEASE']
    require(entry['tag'] == tag, 'manifest does not match requested version')
    package = Path(package)
    if not installed:
        verify_package(package, entry)
        if system == 'macos':
            subprocess.run(['codesign', '--verify', '--strict', str(package)], check=True)
        return

    version, path, *digests = installed
    if system == 'windows':
        expected = nsis_binary_sha256(package, arch)
    else:
        expected, = digests
    verify_binary(Path(path), system, arch, version, entry, expected)
    evidence = dict(entry, system=system, arch=arch, binary_sha256=expected,
                    path=path, version=version, role=role,
                    signature='Developer ID' if system == 'macos' else 'not required')
    record = Path(os.environ['RUNNER_TEMP']) / f'official-{role}.json'
    if record.exists():
        require(json.loads(record.read_text(encoding='utf-8')) == evidence, 'installation changed between rounds')
    record.write_text(json.dumps(evidence), encoding='utf-8')
    # PowerShell 5.1 can treat native stderr as an error even on exit 0.
    stream = sys.stdout if system == 'windows' else sys.stderr
    print('[release] ' + json.dumps(evidence, sort_keys=True), file=stream)


if __name__ == '__main__':
    try:
        main(*sys.argv[1:])
    except (ValueError, KeyError, OSError, struct.error, subprocess.CalledProcessError) as error:
        sys.exit('[release] verification failed: ' + str(error))
