"""Read-only F1 evidence. The caller verifies the sole live editor and its executable."""
import ctypes
import hashlib
import os
import re
import stat
import subprocess
from pathlib import Path, PurePosixPath, PureWindowsPath

from journey_files import require
from release_plan import verification_tags

APP_ID = 'org.euro-office.lite'
VERSIONS = tuple(tag[1:] for tag in verification_tags(os.environ).values())
PROOFS = {'linux': 'flock+proc-fdinfo', 'macos': 'flock+lsof', 'windows': 'sharing-violation+restart-manager'}
# fallback_fonts.rs::ALL, in marker order, pinned to the fonts bundled in both releases.
FALLBACK = {'EOLiteSigns.ttf': (170404, '17f4b6f02c63be10'), 'EOLiteEmoji.ttf': (730908, '04e6a225fefbf197')}
PREFIX = '\\\\?\\'


def _roots(system, pid):
    home = os.environ.get('HOME')
    if system == 'windows':
        base = os.environ.get('LOCALAPPDATA')
    elif system == 'macos':
        base = home and Path(home) / 'Library/Caches'
    else:
        xdg = Path(os.environ.get('XDG_CACHE_HOME', ''))
        base = xdg if xdg.is_absolute() else home and Path(home) / '.cache'
    cache = Path(base) / APP_ID if base else None
    if cache:
        yield cache / 'fonts', 'preferred'
        yield cache / 'tmp', 'fallback'
    if system == 'windows':
        for var in ('TMP', 'TEMP'):
            if os.environ.get(var):
                yield Path(os.environ[var]) / 'euro-office-lite', 'fallback'
        return
    tmp = Path('/tmp' if system == 'macos' else os.environ.get('TMPDIR') or '/tmp')
    stem = f'euro-office-lite-{os.getuid()}'
    yield tmp / stem, 'fallback'
    for parent in (cache, tmp):
        if parent and parent.is_dir():
            for path in parent.glob(f'{stem}-{pid}-*-*'):
                if re.fullmatch(rf'{stem}-{pid}-[0-9]+-[0-9]+', path.name):
                    yield path, 'fallback'


def _plain(path, directory=False):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return False
    return ((stat.S_ISDIR if directory else stat.S_ISREG)(info.st_mode)
            and not (getattr(info, 'st_file_attributes', 0) & 0x400))


def _windows_lock(path):
    # OPEN_EXISTING only. A reader with FILE_SHARE_READ permits another such
    # reader but conflicts with an unshared read. Access denied proves nothing.
    from ctypes import wintypes as wt
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    create = kernel.CreateFileW
    create.argtypes = [wt.LPCWSTR, wt.DWORD, wt.DWORD, wt.LPVOID, wt.DWORD, wt.DWORD, wt.HANDLE]
    create.restype = wt.HANDLE
    kernel.CloseHandle.argtypes = [wt.HANDLE]
    for share in (0, 1):
        handle = create(str(path), 0x80000000, share, None, 3, 0, None)
        if handle != ctypes.c_void_p(-1).value:
            if not kernel.CloseHandle(handle):
                raise LookupError('could not close font lock probe')
            return bool(share)
        if ctypes.get_last_error() != 32 or share:
            raise LookupError('cannot verify font lock sharing mode')


def _windows_owner(path, pid):
    """Query one file only. Never request shutdown or restart of any process."""
    from ctypes import wintypes as wt

    class UniqueProcess(ctypes.Structure):
        _fields_ = [('pid', wt.DWORD), ('started', wt.FILETIME)]

    class ProcessInfo(ctypes.Structure):
        _fields_ = [('process', UniqueProcess), ('app', wt.WCHAR * 256), ('service', wt.WCHAR * 64),
                    ('kind', ctypes.c_int), ('status', wt.ULONG), ('session', wt.DWORD), ('restartable', wt.BOOL)]

    ptr = ctypes.POINTER
    try:
        rm = ctypes.WinDLL('rstrtmgr')
        rm.RmStartSession.argtypes = [ptr(wt.DWORD), wt.DWORD, wt.LPWSTR]
        rm.RmRegisterResources.argtypes = [wt.DWORD, wt.UINT, ptr(wt.LPCWSTR), wt.UINT, ptr(UniqueProcess),
                                          wt.UINT, ptr(wt.LPCWSTR)]
        rm.RmGetList.argtypes = [wt.DWORD, ptr(wt.UINT), ptr(wt.UINT), ptr(ProcessInfo), ptr(wt.DWORD)]
        rm.RmEndSession.argtypes = [wt.DWORD]
        for call in (rm.RmStartSession, rm.RmRegisterResources, rm.RmGetList, rm.RmEndSession):
            call.restype = wt.DWORD
    except (AttributeError, OSError) as error:
        raise LookupError('Restart Manager unavailable') from error

    session = wt.DWORD()
    if rm.RmStartSession(ctypes.byref(session), 0, ctypes.create_unicode_buffer(33)):
        raise LookupError('cannot start font lock query')
    try:
        files = (wt.LPCWSTR * 1)(str(path))
        if rm.RmRegisterResources(session.value, 1, files, 0, None, 0, None):
            raise LookupError('cannot register font lock for query')
        # One slot suffices. ERROR_MORE_DATA, a missing PID or a partial list is inconclusive.
        needed, count, owner, reasons = wt.UINT(), wt.UINT(1), ProcessInfo(), wt.DWORD()
        status = rm.RmGetList(session.value, ctypes.byref(needed), ctypes.byref(count),
                              ctypes.byref(owner), ctypes.byref(reasons))
        if status or reasons.value or needed.value > 1 or count.value != 1 or owner.process.pid != pid:
            raise LookupError('cannot attribute font lock to editor PID')
        return True
    finally:
        if rm.RmEndSession(session.value):
            raise LookupError('cannot close font lock query')


def _unix_owner(path, pid, system):
    if system == 'macos':
        result = subprocess.run(['/usr/sbin/lsof', '-nP', '-a', '-p', str(pid), '-Fpi', str(path)],
                                capture_output=True, timeout=10)
        fields = result.stdout.splitlines()
        return (result.returncode == 0 and f'p{pid}'.encode() in fields
                and f'i{path.stat().st_ino}'.encode() in fields)
    proc = Path('/proc') / str(pid)
    for fd in (proc / 'fd').iterdir():
        try:
            if not fd.samefile(path):
                continue
            info = (proc / 'fdinfo' / fd.name).read_text()
        except FileNotFoundError:
            continue
        if re.search(rf'^lock:\s+\d+:\s+FLOCK\s+ADVISORY\s+READ\s+{pid}\s', info, re.M):
            return True
    return False


def _active(path, pid, system):
    if system == 'windows':
        return _windows_lock(path) and _windows_owner(path, pid)
    import fcntl
    with path.open('rb') as stream:
        if not os.path.samestat(os.fstat(stream.fileno()), path.lstat()):
            raise LookupError('replaced font lock')
        try:
            fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            if not _unix_owner(path, pid, system):
                raise LookupError('cannot attribute font lock to editor PID')
            # Also exclude an exclusive writer. The probe drops its own lock on close.
            fcntl.flock(stream, fcntl.LOCK_SH | fcntl.LOCK_NB)
            return True
    return False


def _generation(system, pid):
    active = []
    try:
        for root, kind in dict(_roots(system, pid)).items():
            if not _plain(root, directory=True):
                continue
            info = root.stat()
            if system != 'windows' and (info.st_uid != os.getuid() or info.st_mode & 0o077):
                continue
            parent = root / 'font-generations'
            if not _plain(parent, directory=True):
                continue
            for folder in parent.iterdir():
                lock = folder / 'in-use.lock'
                if _plain(folder, directory=True) and _plain(lock) and _active(lock, pid, system):
                    active.append((root, kind, folder))
    except (OSError, subprocess.SubprocessError) as error:
        raise LookupError('cannot inspect font generation activity') from error
    if len(active) != 1:
        raise LookupError(f'expected one active font generation, found {len(active)}')
    return active[0]


def _binaries(system, executable):
    if system == 'linux':
        return PurePosixPath('/usr/lib/Euro-Office-Lite/binaries')
    if system == 'macos':
        return PurePosixPath(executable).parents[1] / 'Resources/binaries'
    return PureWindowsPath(executable.removeprefix(PREFIX)).parent / 'binaries'


def _linux_targets(roots):
    # x2t_task.rs adds the real directories of fonts reached only through symlinks.
    stack = [(root, 0) for root in roots]
    canonical = [root.resolve() for root in roots]
    while stack:
        parent, depth = stack.pop()
        for path, info in _children(parent):
            if stat.S_ISLNK(info.st_mode):
                try:
                    target = path.resolve(strict=True)
                except (OSError, RuntimeError):
                    continue
                if not target.is_dir():
                    if target.suffix.lower() not in ('.ttf', '.otf', '.ttc', '.pfb', '.pfa'):
                        continue
                    target = target.parent
                if not any(target.is_relative_to(root) for root in canonical):
                    yield target
            elif stat.S_ISDIR(info.st_mode) and depth + 1 < 8:
                stack.append((path, depth + 1))


def _font_dirs(system, binaries):
    dirs = [binaries / 'fonts']
    home = os.environ.get('HOME')
    if system == 'linux':
        roots = [Path(p) for p in ('/run/host/fonts', '/run/host/local-fonts', '/run/host/user-fonts',
                                  '/usr/share/fonts', '/usr/local/share/fonts', '/usr/share/X11/fonts')]
        if home:
            roots += [Path(home) / '.local/share/fonts', Path(home) / '.fonts']
        roots = [p for p in roots if p.is_dir()]
        dirs += roots + list(_linux_targets(roots))
    elif system == 'macos':
        dirs += [Path('/System/Library/Fonts'), Path('/Library/Fonts')]
        if home:
            dirs.append(Path(home) / 'Library/Fonts')
    else:
        if os.environ.get('WINDIR'):
            dirs.append(Path(os.environ['WINDIR']) / 'Fonts')
        if os.environ.get('LOCALAPPDATA'):
            local = Path(os.environ['LOCALAPPDATA'])
            dirs += [local / 'Microsoft/Windows/Fonts', local / 'Microsoft/FontCache/4/CloudFonts']
    return sorted(set(dirs), key=lambda p: p.parts)


def _children(folder):
    try:
        for child in folder.iterdir():
            try:
                yield child, child.lstat()
            except OSError:
                continue
    except OSError:
        return


def _subdirs(folder):
    return sorted(((p, info.st_mtime_ns) for p, info in _children(folder) if stat.S_ISDIR(info.st_mode)),
                  key=lambda pair: pair[0].name)


def _fingerprints(folders):
    # temp_layout.rs: breadth-first, four levels, one shared budget excluding roots.
    budget = 2000
    for folder in folders:
        try:
            newest = max(0, folder.stat().st_mtime_ns)
        except OSError:
            yield dict(path=str(folder), missing=True)
            continue
        count, truncated, level = 1, False, [folder]
        for _ in range(4):
            following = []
            for parent in level:
                for path, stamp in _subdirs(parent):
                    if not budget:
                        truncated = True
                        break
                    budget -= 1
                    count += 1
                    newest = max(newest, stamp)
                    following.append(path)
                if truncated:
                    break
            level = following
            if truncated:
                break
        yield dict(path=str(folder), mtime_ns=newest, dirs=count,
                   truncated=truncated or any(_subdirs(p) for p in level))


def _marker(version, binaries, fonts):
    fallback = ' '.join(f'{name}:{size}:{digest}' for name, (size, digest) in FALLBACK.items())
    lines = [version, 'binaries\t' + binaries, 'fallback\t' + fallback]
    for row in fonts:
        value = 'missing' if row.get('missing') else f"{row['mtime_ns']}\t{row['dirs']}"
        lines.append(row['path'] + '\t' + value + ('\ttruncated' if row.get('truncated') else ''))
    return '\n'.join(lines) + '\n'


def _fallback(folder, js):
    for name, (size, expected) in FALLBACK.items():
        listed = f'fallback-fonts/{name}"'.encode() in js
        if listed:
            path = folder / 'fallback-fonts' / name
            require(_plain(path.parent, directory=True) and _plain(path) and path.stat().st_size == size,
                    'missing or incomplete listed fallback')
            digest = 0xcbf29ce484222325
            for byte in path.read_bytes():
                digest = ((digest ^ byte) * 0x100000001b3) & 0xffffffffffffffff
            require(f'{digest:016x}' == expected, 'wrong fallback font')
        yield dict(name=name, size=size, fnv1a=expected, listed=listed)


def _check_font_paths(system, data, index):
    if system == 'windows':
        require(b'"/?/' not in data and b'\\\\?\\' not in index, 'extended Windows font paths')


def _root_id(root):
    # Use stat on the directory itself. Windows DirEntry.stat may return zero IDs.
    try:
        info = root.stat()
    except OSError as error:
        raise LookupError('cannot identify font profile') from error
    if not info.st_ino:
        raise LookupError('cannot identify font root inode')
    return str(info.st_dev), str(info.st_ino)


def snapshot(package, pid):
    """Read the unique held generation twice around the evidence collection."""
    system, version = package['system'], package['version']
    require(system in PROOFS and version in VERSIONS and type(pid) is int and pid > 0, 'invalid F1 identity')
    root, kind, folder = _generation(system, pid)
    device, inode = _root_id(root)
    marker = folder / '.fonts_generated'
    js = folder / 'AllFonts.js'
    selection = folder / 'font_selection.bin'
    require(all(_plain(p) and p.stat().st_size for p in (marker, js, selection)), 'incomplete font generation')
    binaries = Path(_binaries(system, package['path']))
    canonical = str(binaries.resolve(strict=True))
    if system == 'windows' and not canonical.startswith(PREFIX):
        canonical = PREFIX + canonical
    fonts = list(_fingerprints(_font_dirs(system, binaries)))
    expected = _marker(version, canonical, fonts)
    require(marker.read_bytes() == expected.encode(), 'stale font marker or sources')
    data, index = js.read_bytes(), selection.read_bytes()
    _check_font_paths(system, data, index)
    item = dict(system=system, arch=package['arch'], version=version, pid=pid, executable=package['path'],
                root=str(root), root_kind=kind, root_dev=device, root_ino=inode,
                generation=folder.name, generation_path=str(folder), lock_pid=pid, lock_proof=PROOFS[system],
                marker=expected, marker_mtime_ns=marker.stat().st_mtime_ns,
                marker_sha256=hashlib.sha256(expected.encode()).hexdigest(), binaries=canonical, fonts=fonts,
                all_fonts_sha256=hashlib.sha256(data).hexdigest(), all_fonts_size=len(data),
                font_selection_size=len(index), font_selection_sha256=hashlib.sha256(index).hexdigest(),
                fallback_fonts=list(_fallback(folder, data)))
    if _generation(system, pid) != (root, kind, folder) or _root_id(root) != (device, inode):
        raise LookupError('active generation changed while sampling')
    validate_snapshot(item, package)
    return item


def _positive(value):
    return type(value) is int and value > 0


def _validate(item):
    system, version = item['system'], item['version']
    require(system in PROOFS and item['lock_proof'] == PROOFS[system], 'wrong lock proof')
    require(_positive(item['lock_pid']) and item['lock_pid'] == item['pid'], 'wrong font lock PID')
    require(version in VERSIONS and item['arch'] in ('x86_64', 'aarch64'), 'unexpected release or architecture')
    path = PureWindowsPath if system == 'windows' else PurePosixPath
    root = path(item['root'])
    require(root.is_absolute() and '..' not in root.parts and path(item['executable']).is_absolute(),
            'invalid F1 paths')
    preferred = root.parts[-2:] == (APP_ID, 'fonts')
    fallback = (root.parts[-2:] == (APP_ID, 'tmp') or
                (root.name == 'euro-office-lite' if system == 'windows' else
                 re.fullmatch(r'euro-office-lite-[0-9]+(?:-[0-9]+-[0-9]+-[0-9]+)?', root.name)))
    require((preferred and item['root_kind'] == 'preferred') or (fallback and item['root_kind'] == 'fallback'),
            'wrong font root')
    for field in ('root_dev', 'root_ino'):
        require(re.fullmatch(r'0|[1-9][0-9]*', item[field]), 'invalid ' + field)
    require(item['root_ino'] != '0', 'missing font root inode')
    name = item['generation']
    require(re.fullmatch(r'[0-9]+-[0-9]+-[0-9]+', name) and
            item['generation_path'] == str(root / 'font-generations' / name), 'wrong generation path')
    for field in ('pid', 'marker_mtime_ns', 'all_fonts_size', 'font_selection_size'):
        require(_positive(item[field]), 'invalid ' + field)
    for field in ('all_fonts_sha256', 'font_selection_sha256'):
        require(re.fullmatch('[0-9a-f]{64}', item[field]), 'invalid ' + field)
    binaries = _binaries(system, item['executable'])
    if system == 'windows':
        require(item['binaries'].startswith(PREFIX), 'missing canonical Windows prefix')
    require(path(item['binaries'].removeprefix(PREFIX) if system == 'windows' else item['binaries']) == binaries,
            'wrong binaries folder')
    folders, names, budget = [], [], 2000
    for source in item['fonts']:
        folder = path(source['path'])
        require(folder.is_absolute() and not any(c in source['path'] for c in '\t\r\n')
                and '..' not in folder.parts, 'invalid font source')
        names.append(folder)
        if 'missing' in source:
            require(source['missing'] is True and source == dict(path=str(folder), missing=True), 'invalid missing source')
        else:
            require(type(source['mtime_ns']) is int and source['mtime_ns'] >= 0 and _positive(source['dirs'])
                    and type(source['truncated']) is bool, 'invalid source fingerprint')
            budget -= source['dirs'] - 1
            folders.append(folder)
    require(names == sorted(set(names), key=lambda p: p.parts) and budget >= 0, 'invalid source inventory')
    require(binaries / 'fonts' in folders, 'missing bundled fonts')
    require(len(item['fallback_fonts']) == len(FALLBACK), 'missing fallback metadata')
    for row, (font, (size, digest)) in zip(item['fallback_fonts'], FALLBACK.items()):
        require(row['name'] == font and row['size'] == size and row['fnv1a'] == digest
                and type(row['listed']) is bool, 'invalid fallback metadata')
    require(item['marker'] == _marker(version, item['binaries'], item['fonts']) and
            item['marker_sha256'] == hashlib.sha256(item['marker'].encode()).hexdigest(), 'stale font marker')


def validate_snapshot(item, package):
    """Validate an archived observation without accessing the original machine."""
    try:
        _validate(item)
        require(all(item[key] == package[key] for key in ('system', 'arch', 'version'))
                and item['executable'] == package['path'], 'snapshot/package mismatch')
        role = 'previous' if item['version'] == VERSIONS[0] else 'target'
        require(package.get('role', role) == role and package.get('tag', 'v' + item['version']) == 'v' + item['version'],
                'wrong F1 release')
    except (KeyError, TypeError, AttributeError, IndexError) as error:
        raise ValueError('incomplete font snapshot') from error


def validate_transition(before, after):
    try:
        _validate(before)
        _validate(after)
        require((before['version'], after['version']) == VERSIONS, 'wrong font upgrade pair')
        require(all(before[key] == after[key] for key in ('system', 'arch', 'executable')), 'mixed font upgrade')
        require(all(before[key] == after[key] for key in ('root', 'root_kind', 'root_dev', 'root_ino')),
                'changed font profile')
        require(before['generation'] != after['generation'], 'reused font generation')
    except (KeyError, TypeError, AttributeError, IndexError) as error:
        raise ValueError('incomplete font transition') from error
