"""Read-only verification of the official macOS images and the installed app."""
import os
import plistlib
import subprocess
import tempfile
from pathlib import Path, PurePosixPath

from release_identity import require, verify_binary

APP = PurePosixPath('/Applications/Euro-Office-Lite.app')
IDENTIFIER = 'org.euro-office.lite'


def check_host(arch, ci):
    runner = {'x86_64': 'X64', 'aarch64': 'ARM64'}.get(arch)
    require(runner and os.environ.get('HARNESS_SYSTEM', 'macos') == 'macos', 'wrong Mac system')
    for key, value in [('HARNESS_ARCH', arch), ('RUNNER_ARCH', runner)]:
        if ci or key in os.environ:
            require(os.environ.get(key) == value, 'wrong ' + key)


def check_signature(path):
    subprocess.run(['codesign', '--verify', '--strict', path], check=True, timeout=60)


def check_bundle(app, entry):
    with (app / 'Contents/Info.plist').open('rb') as stream:
        info = plistlib.load(stream)
    name = info['CFBundleExecutable']
    require(name and name == Path(name).name and name not in ('.', '..'), 'invalid bundle executable')
    exe = app / 'Contents/MacOS' / name
    require(info['CFBundleIdentifier'] == IDENTIFIER and entry['signature'] == 'Developer ID'
            and entry['path'] == str(APP / 'Contents/MacOS' / name)
            and entry['version'] == info['CFBundleShortVersionString'], 'wrong Mac bundle identity')
    require(not app.is_symlink() and exe.resolve().parent == app.resolve() / 'Contents/MacOS'
            and not exe.is_symlink(), 'unexpected bundle path')
    verify_binary(exe, 'macos', entry['arch'], entry['version'], entry, entry['binary_sha256'])
    return exe


def check_image(path, entry):
    check_signature(path)
    # Never recursively remove a mount point, even if detach fails.
    mount = Path(tempfile.mkdtemp(prefix='eol-journey-'))
    attached = False
    try:
        subprocess.run(['hdiutil', 'attach', '-readonly', '-nobrowse', '-noautoopen',
                        '-mountpoint', mount, path.resolve()], check=True, timeout=90, stdout=subprocess.DEVNULL)
        attached = True
        apps = list(mount.glob('*.app'))
        require(len(apps) == 1, 'expected one app in DMG')
        check_bundle(apps[0], entry)
    finally:
        # hdiutil can time out after the volume has already appeared.
        if attached or mount.is_mount():
            subprocess.run(['hdiutil', 'detach', mount], check=True, timeout=60)
        if mount.is_dir() and not mount.is_mount():
            mount.rmdir()
