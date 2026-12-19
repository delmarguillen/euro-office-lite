"""Editor journeys on the upgraded keep profile, before the next state reset."""
import hashlib
import json
import os
import secrets
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from itertools import groupby
from pathlib import Path, PurePosixPath, PureWindowsPath
from xml.etree import ElementTree as ET

from fetch_release import sha256_of
from journey_files import make_document, verify_document, require
from release_identity import verify_package
from release_plan import validate
from release_results import validate_round

HERE = Path(__file__).resolve().parent
REPORT_VERSION = 2
EDITORS = ('docx', 'xlsx', 'pptx')
STEPS = ('input', 'open', 'edit', 'save', 'close', 'reopen', 'read', 'export', 'finish')
TAGS = {'previous': 'v0.18.15-alpha', 'target': 'v0.18.16-alpha'}
EXPECTED = {
    'input': 'original matches fixture',
    'open': 'verified executable opens original',
    'edit': 'edit submitted in the app',
    'save': 'file changes and stabilizes',
    'close': 'process exits and saved OOXML matches edit',
    'reopen': 'new process opens same path and saved bytes',
    'read': 'editor model matches edit and screenshot exists',
    'export': 'same process produces new PDF with expected text and layout',
    'finish': 'clean exit and saved document intact',
}


def read(path):
    return json.loads(path.read_text(encoding='utf-8-sig'))


def verify_state(kind, token, state):
    lines = state.splitlines()
    if kind == 'docx':
        expected = ['pages=1', 'text=Reference ' + token, 'text=Report Edit' + token]
    elif kind == 'xlsx':
        expected = ['47', 'A1*3+7', str(47 * 3 + 7), 'Ref' + token]
    else:
        require(len(lines) == 3 and lines[0].isdigit() and lines[0] == lines[1],
                'expected a title placeholder in editor')
        require(lines[2] == 'Title Edit' + token, 'wrong editor state: unexpected title')
        return
    require(lines == expected, f'wrong editor state: {lines!r}')


def check_lines(bitmap, rows, page_width, page_height):
    # Font extents can overlap on adjacent lines. Look for actual white space in the render.
    magic, size, pixels = bitmap.split(b'\n', 2)
    width, height = map(int, size.split())
    stride = (width + 7) // 8
    require(magic.rstrip(b'\r') == b'P4' and len(pixels) == height * stride, 'invalid monochrome render')
    ink = [y for y in range(height) if any(pixels[y*stride:(y+1)*stride])]
    bands = [[y for _, y in group] for _, group in groupby(enumerate(ink), lambda pair: pair[1]-pair[0])]
    require(len(bands) == len(rows), 'missing, overlapping or extra lines of ink')
    for band, row in zip(bands, rows):
        center = (band[0] + band[-1]) * page_height / (2 * height)
        require(all(top <= center <= bottom for _, top, _, bottom in row), 'ink outside text box')
        for left, _, right, _ in row:
            start = int(left * width / page_width)
            end = min(width, int(right * width / page_width) + 1)
            columns = [x for x in range(start, end)
                       if any(pixels[y*stride + x//8] & (128 >> (x % 8)) for y in band)]
            require(columns and columns[-1]-columns[0] >= .65*(end-start), 'missing visible PDF word')


def verify_pdf(kind, token, path):
    def poppler(command, *args):
        return subprocess.check_output([command, *args], timeout=30, stderr=subprocess.DEVNULL)

    def number(value):
        try:
            return float(value)
        except (TypeError, ValueError):
            raise ValueError('invalid PDF coordinates') from None

    xml = poppler('pdftotext', '-bbox', path, '-')
    pages = ET.fromstring(xml).findall('.//{*}page')
    require(len(pages) == 1, 'expected one PDF page')
    page, = pages
    words = page.findall('.//{*}word')
    expected = {'carlito': ['Regular', token, 'Bold', token],
                'docx': ['Reference', token, 'Report', 'Edit' + token],
                'xlsx': ['47', str(47 * 3 + 7), 'Ref' + token],
                'pptx': ['Title', 'Edit' + token]}[kind]
    actual = [word.text for word in words]
    require(actual == expected, 'wrong PDF text')
    w, h = (number(page.get(k)) for k in ('width', 'height'))
    boxes = []
    for word in words:
        x, y, right, bottom = (number(word.get(k)) for k in ('xMin', 'yMin', 'xMax', 'yMax'))
        require(0 < x < right < w and 0 < y < bottom < h, 'clipped PDF word')
        if kind == 'pptx':
            require(.1*w <= x < right <= .9*w and .3*h <= y < bottom <= .7*h,
                    'title outside placeholder')
        boxes.append((x, y, right, bottom))
    rows = [boxes[:2], boxes[2:]] if kind in ('docx', 'carlito') else [boxes]
    for row in rows:
        for first, second in zip(row, row[1:]):
            require(first[2] <= second[0] and abs(first[1]-second[1]) < 3, 'wrong PDF layout')
    if kind in ('docx', 'carlito'):
        require(abs(boxes[0][0]-boxes[2][0]) < 2 and boxes[0][1] < boxes[2][1], 'paragraph order')
    if kind == 'xlsx':
        require(all(abs((b[0]+b[2])/2 - center) < 25 for b, center in zip(boxes, (111, 233, 355))),
                'unexpected spreadsheet columns')
    mono = ('-singlefile', '-mono', '-r', '110', path)
    if sys.platform == 'win32':
        # Keep binary pixels out of the Windows text-mode stdout path.
        with tempfile.TemporaryDirectory() as temp:
            poppler('pdftoppm', *mono, Path(temp) / 'page')
            bitmap = (Path(temp) / 'page.pbm').read_bytes()
    else:
        bitmap = poppler('pdftoppm', *mono)
    check_lines(bitmap, rows, w, h)
    fonts = poppler('pdffonts', path)
    entries = fonts.splitlines()[2:]
    require(entries and all(len(line.split()) >= 5 and line.split()[-5] == b'yes' for line in entries),
            'font not embedded')
    if kind == 'docx':
        require(any(b'Bold' in font for font in entries), 'missing bold PDF font')
    poppler('pdftoppm', '-singlefile', '-png', '-r', '110', path, path.with_suffix(''))
    require(path.with_suffix('.png').stat().st_size > 0, 'no PDF render')
    path.with_suffix('.html').write_bytes(xml)
    path.with_suffix('.fonts').write_bytes(fonts)


def selection():
    arch = os.environ['HARNESS_ARCH']
    require(os.environ['HARNESS_MODE'] == 'release' and sys.platform == 'linux'
            and arch in ('x86_64', 'aarch64') and os.uname().machine == arch,
            'editor journeys require native Linux release packages')
    manifest = json.loads(os.environ['HARNESS_MANIFEST'])
    validate('linux', TAGS, manifest)
    require(os.environ['HARNESS_RELEASE'] == TAGS['target'] and
            os.environ['HARNESS_PREVIOUS'] == TAGS['previous'], 'wrong pilot release pair')
    return manifest[arch]


def preflight(previous, target):
    selected = selection()
    verify_package(previous, selected['previous'])
    verify_package(target, selected['target'])


def verify_keep(root):
    result = read(root / 'upgrade.json')
    validate_round('keep', result)
    selected = selection()
    packages = {}
    for role, key in [('previous', 'from'), ('target', 'to')]:
        tag = TAGS[role]
        data = read(Path(os.environ['RUNNER_TEMP']) / f'official-{role}.json')
        require(all(data.get(k) == v for k, v in selected[role].items()), 'manifest mismatch')
        require(data['system'] == 'linux' and data['arch'] == os.environ['HARNESS_ARCH'] and data['role'] == role
                and data['version'] == tag[1:] and data['path'] == '/usr/bin/euro-office-lite'
                and data['tag'] == tag and result[key] == data['name']
                and result[key + '_binary_sha256'] == data['binary_sha256'], 'wrong upgrade identity')
        packages[role] = data
    target = packages['target']
    require(packages['previous']['binary_sha256'] != target['binary_sha256'], 'unchanged binary')
    require(sha256_of(Path(target['path'])) == target['binary_sha256'], 'wrong installed executable')
    return packages


def process_matches(pid, doc, target):
    proc = Path('/proc') / str(pid)
    require((proc / 'exe').resolve() == Path(target['path']) and
            (proc / 'exe').samefile(target['path']), 'wrong process executable')
    require(os.fsencode(doc) in (proc / 'cmdline').read_bytes().split(b'\0'), 'wrong process file')


def binary_digest(pid, target):
    digest = sha256_of(Path('/proc') / str(pid) / 'exe')
    require(digest == target['binary_sha256'], 'wrong running binary')
    return digest


def mac_png_digest(path):
    """Validate a complete non-interlaced RGB(A) screencapture, with bounded inflation."""
    limit = 64 << 20
    with path.open('rb') as stream:
        data = memoryview(stream.read(limit + 1))
    require(len(data) <= limit, 'oversized PNG')
    require(data[:8] == b'\x89PNG\r\n\x1a\n', 'not a PNG')
    offset = 8
    decoder = zlib.decompressobj()
    stride = expected = decoded = 0
    palette = started = ended = False
    while True:
        require(offset + 12 <= len(data), 'truncated PNG')
        size, kind = struct.unpack_from('>I4s', data, offset)
        end = offset + 8 + size
        require(end + 4 <= len(data), 'truncated PNG')
        crc, = struct.unpack_from('>I', data, end)
        require(zlib.crc32(data[offset+4:end]) == crc, 'bad PNG checksum')
        chunk = data[offset+8:end]
        if offset == 8:
            require(kind == b'IHDR' and size == 13, 'invalid PNG header')
            w, h, depth, color, compression, filtering, interlace = struct.unpack('>IIBBBBB', chunk)
            require(w >= 640 and h >= 400, 'small screenshot')
            require(depth in (8, 16) and color in (2, 6) and not (compression or filtering or interlace),
                    'unsupported Mac PNG format')
            stride = 1 + w * (3 if color == 2 else 4) * (depth // 8)
            expected = stride * h
            require(expected <= 128 << 20, 'oversized PNG raster')
        elif kind == b'PLTE':
            require(not started and not palette and 0 < size <= 768 and size % 3 == 0, 'invalid PNG palette')
            palette = True
        elif kind == b'IDAT':
            require(not ended, 'nonconsecutive PNG image data')
            started = True
            for start in range(0, size, 32768):
                block = chunk[start:start+32768]
                while block:
                    try:
                        pixels = decoder.decompress(block, min(1 << 20, expected - decoded + 1))
                    except zlib.error:
                        raise ValueError('invalid PNG compression') from None
                    require(not decoder.unused_data and decoded + len(pixels) <= expected, 'excess PNG data')
                    # For truecolor every byte is legal once the row filter is known.
                    require(all(f <= 4 for f in pixels[(-decoded) % stride::stride]), 'invalid PNG row filter')
                    decoded += len(pixels)
                    block = decoder.unconsumed_tail
        elif kind == b'IEND':
            require(size == 0 and end + 4 == len(data), 'invalid PNG end')
            require(decoder.eof and decoded == expected, 'incomplete PNG raster')
            return hashlib.sha256(data).hexdigest()
        else:
            require(kind.isalpha() and kind[:1].islower() and kind[2:3].isupper(), 'unexpected PNG chunk')
            ended = started
        offset = end + 4


def screenshot_digest(folder, pid, *, edited=False, mac=False):
    owner, window = (folder / ('edited-window.txt' if edited else 'window.txt')).read_text().split()
    require(int(owner) == pid and int(window) > 0, 'wrong window owner')
    path = folder / ('edited.png' if edited else 'reopened.png')
    if mac or edited:
        return mac_png_digest(path)
    with path.open('rb') as stream:
        header = stream.read(24)
    require(len(header) == 24 and header.startswith(b'\x89PNG\r\n\x1a\n'), 'not a PNG')
    width, height = struct.unpack('>II', header[16:])
    require(width >= 640 and height >= 400, 'small screenshot')
    return sha256_of(path)


def exit_status(folder, launch):
    status = int((folder / (launch + '.status')).read_text())
    require(status == 0, f'abnormal process exit: {status}')
    return status


class JourneyBlocked(Exception):
    """The harness could not establish a precondition for the next action."""


def title_state(gui, token, edit=None):
    try:
        state = gui('title', '').decode('utf-8')
    except (OSError, UnicodeError, subprocess.SubprocessError):
        raise JourneyBlocked('title probe unavailable') from None
    lines = state.splitlines()
    if len(lines) != 3 or not all(t.isdecimal() and len(t) <= 4 for t in lines[:2]):
        raise JourneyBlocked('invalid title probe response')
    actual, title_type, text = lines
    if edit is None:
        verify_state('pptx', token, state)
        return '\n'.join(lines) + '\n'
    # Only the synthetic text belongs in the uploaded report, never inspector errors.
    edit['pre_save'] = dict(placeholder=actual, title_type=title_type, length=len(text),
                            title=text if text in ('Title', 'Title Edit' + token) else 'other')
    if actual != title_type:
        raise JourneyBlocked('wrong title placeholder before save')
    try:
        verify_state('pptx', token, state)
    except ValueError:
        raise JourneyBlocked('title edit not observed') from None


def record_cleanup(gui, folder, launch):
    cleanup = {}
    try:
        gui('close', launch)
        cleanup['close'] = 'requested'
    except subprocess.CalledProcessError as error:
        cleanup['close'] = 'forced' if error.returncode == 3 else 'failed'
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        cleanup['close'] = type(error).__name__
    try:
        cleanup['exit'] = int((folder / (launch + '.status')).read_text())
    except (ValueError, OSError):
        cleanup['exit'] = None
    return cleanup


def exercise(folder, kind, token, target, rows, adapter=None):
    folder.mkdir()
    mac = target.get('system') == 'macos'
    doc = folder / f'{kind}-{token}.{kind}'
    original = folder / ('original.' + kind)
    pid = None

    def gui(action, argument=token):
        if adapter:
            return adapter.action(action, doc, argument)
        if pid:
            process_matches(pid, doc, target)
        with (folder / 'actions.log').open('a') as stream:
            output = subprocess.PIPE if action == 'title' else stream
            errors = subprocess.DEVNULL if action == 'title' else subprocess.STDOUT
            return subprocess.run(['bash', HERE / 'journey.sh', action, doc, str(pid or ''), argument],
                                  stdout=output, stderr=errors, timeout=230, check=True).stdout

    try:
        for row in rows:
            step = row['step']
            started = time.monotonic()
            row['outcome'] = 'blocked'
            try:
                if step == 'input':
                    make_document(original, token)
                    verify_document(original, token, False)
                    shutil.copyfile(original, doc)
                    initial = sha256_of(original)
                    require(sha256_of(doc) == initial, 'wrong input copy')
                    row.update(path=str(doc), sha256=initial)
                if step in ('open', 'reopen'):
                    before = initial if step == 'open' else saved
                    require(sha256_of(doc) == before, 'file changed before launch')
                    gui(step)
                    pid = int((folder / (step + '.pid')).read_text())
                    if adapter:
                        digest = adapter.verify(pid, doc)
                        row['executable'] = str(adapter.exe)
                    else:
                        process_matches(pid, doc, target)
                        digest = binary_digest(pid, target)
                    row.update(pid=pid, path=str(doc), sha256=sha256_of(doc), binary_sha256=digest)
                    require(row['sha256'] == before, 'changed while opening')
                    if step == 'open':
                        first = pid
                    else:
                        require(pid != first, 'same process on reopen')
                if step == 'edit':
                    gui('edit')
                    if mac and kind == 'pptx':
                        row['edit_capture'] = screenshot_digest(folder, pid, edited=True)
                    elif kind == 'pptx':
                        row['expected'] = 'edited title observed in the app before save'
                        title_state(gui, token, row)
                if step == 'save':
                    gui('save', initial)
                    saved = sha256_of(doc)
                    require(initial != saved, 'unchanged after save')
                    row.update(path=str(doc), sha256=saved)
                if step in ('close', 'finish'):
                    launch = 'open' if step == 'close' else 'reopen'
                    gui('close', launch)
                    row['exit'] = exit_status(folder, launch)
                    if not adapter:
                        require(not Path(f'/proc/{pid}').exists(), 'process still alive')
                    pid = None
                    require(sha256_of(doc) == saved, 'saved file changed at close')
                    verify_document(doc, token, True)
                if step == 'read':
                    if mac:
                        gui('read', '')
                        row.update(observation='window-capture', visual_review='pending')
                    elif kind == 'pptx':
                        state = title_state(gui, token)
                        (folder / 'state.txt').write_text(state)
                        gui('read', '')
                    elif adapter:
                        state = adapter.read_state(doc, kind, token)
                        gui('read', '')
                    else:
                        gui('read')
                        state = (folder / 'state.txt').read_text()
                        verify_state(kind, token, state)
                    if not mac:
                        row['state'] = state
                    row.update(pid=pid, screenshot=screenshot_digest(folder, pid, mac=mac))
                if step == 'export':
                    pdf = folder / 'export.pdf'
                    require(not pdf.exists(), 'preexisting PDF')
                    gui('export')
                    if adapter:
                        adapter.verify(pid, doc)
                    else:
                        process_matches(pid, doc, target)
                    verify_pdf(kind, token, pdf)
                    row.update(pid=pid, path=str(pdf), sha256=sha256_of(pdf),
                               render=sha256_of(folder / 'export.png'))
                row['outcome'] = 'passed'
            finally:
                row['seconds'] = round(time.monotonic() - started, 3)
    except (JourneyBlocked, ValueError, OSError, subprocess.SubprocessError, ET.ParseError) as error:
        row['error'] = str(error)
        if kind == 'pptx' and step == 'save' and isinstance(error, subprocess.CalledProcessError):
            reasons = {4: 'save-key-failed', 5: 'save-not-written'}
            row['error'] = reasons.get(error.returncode, 'save action failed')
        if isinstance(error, ValueError):
            row['outcome'] = 'failed'
        print(f"{kind} {step}: {row['error']}", file=sys.stderr)
        if kind == 'pptx' and step == 'save':
            try:
                digest = sha256_of(doc)
                row.update(sha256=digest, changed=digest != initial)
            except OSError:
                row.update(sha256=None, changed=None)
        if adapter:
            row['cleanup'] = adapter.cleanup()
        elif pid and Path(f'/proc/{pid}').exists():
            launch = 'reopen' if (folder / 'reopen.pid').exists() else 'open'
            if kind == 'pptx':
                row['cleanup'] = record_cleanup(gui, folder, launch)
            else:
                gui('close', launch)


def audit_title(report, steps, token):
    state = steps['read']['state']
    verify_state('pptx', token, state)
    if 'format_version' in report:
        require(report['format_version'] == REPORT_VERSION, 'unknown journey report version')
    elif 'pre_save' not in steps['edit'] and steps['edit'].get('expected') == EXPECTED['edit']:
        return  # Original reports only probed the reopened title.
    actual, title_type, text = state.splitlines()
    expected = dict(placeholder=actual, title_type=title_type, length=len(text), title=text)
    require(steps['edit'].get('pre_save') == expected, 'inconsistent pre-save title')


def audit(directory, report, packages):
    require(report['round'] == 'keep' and report['packages'] == packages, 'wrong package evidence')
    require(set(report['editors']) == set(EDITORS), 'incomplete editor matrix')
    windows = packages['target'].get('system') == 'windows'
    mac = packages['target'].get('system') == 'macos'
    if mac:
        require(report.get('format_version') == REPORT_VERSION and report.get('source') == 'upgrade'
                and report.get('installed_exe') == packages['target']['path'], 'wrong Mac upgrade identity')
        require(report.get('visual_review') == 'pending', 'unverified Mac review')
        captures = set()
    if windows:
        require(report.get('format_version') == REPORT_VERSION, 'wrong Windows report version')
        require(report.get('source') in ('local-validation', 'upgrade'), 'unknown journey source')
        if report['source'] == 'local-validation':
            require(report['run'] == 'local', 'expected local validation')
        else:
            require(report['installed_exe'] == packages['target']['path'], 'wrong installed executable')
    for kind, item in report['editors'].items():
        rows = item['stages']
        require([row['step'] for row in rows] == list(STEPS), 'missing or duplicate stage')
        require(all(row['outcome'] == 'passed' and row['seconds'] >= 0 for row in rows),
                f'incomplete {kind} journey')
        steps = {row['step']: row for row in rows}
        folder = directory / kind
        token = item['token']
        original = folder / ('original.' + kind)
        saved = folder / f'{kind}-{token}.{kind}'
        require(all(steps[s]['path'] == steps['save']['path'] for s in ('input', 'open', 'reopen')),
                'different document path')
        path_type = PureWindowsPath if windows else PurePosixPath if mac else Path
        require(path_type(steps['save']['path']).name == saved.name, 'wrong input file')
        if windows or mac:
            require(path_type(steps['save']['path']).is_absolute() and
                    path_type(steps['save']['path']).with_name('export.pdf') == path_type(steps['export']['path']),
                    'wrong export path')
        require(steps['open']['pid'] != steps['reopen']['pid'] == steps['read']['pid'] == steps['export']['pid'],
                'wrong editor session')
        for launch, close in [('open', 'close'), ('reopen', 'finish')]:
            if windows or mac:
                require(steps[launch]['executable'] == report['installed_exe'], 'wrong executable path')
            require(steps[launch]['binary_sha256'] == packages['target']['binary_sha256'], 'wrong binary')
            require(steps[launch]['pid'] == int((folder / (launch + '.pid')).read_text()), 'wrong process ID')
            require(steps[close]['exit'] == exit_status(folder, launch), 'wrong exit status')
        require(steps['input']['sha256'] == steps['open']['sha256'] == sha256_of(original), 'wrong original')
        require(steps['save']['sha256'] == steps['reopen']['sha256'] == sha256_of(saved), 'wrong saved file')
        require(steps['export']['sha256'] == sha256_of(folder / 'export.pdf'), 'wrong PDF')
        require(steps['export']['render'] == sha256_of(folder / 'export.png'), 'wrong render')
        require(steps['read']['screenshot'] == screenshot_digest(folder, steps['reopen']['pid'], mac=mac),
                'wrong screenshot')
        verify_document(original, token, False)
        verify_document(saved, token, True)
        if mac:
            observed = steps['read']
            require(observed.get('observation') == 'window-capture' and observed.get('visual_review') == 'pending'
                    and observed['expected'] == MAC_READ and 'state' not in observed and 'pre_save' not in steps['edit']
                    and not (folder / 'state.txt').exists(), 'unexpected Mac state claim')
            require(observed['screenshot'] not in captures, 'duplicate screenshot')
            captures.add(observed['screenshot'])
            if kind == 'pptx':
                edited = screenshot_digest(folder, steps['open']['pid'], edited=True)
                require(steps['edit'].get('edit_capture') == edited, 'wrong edited title screenshot')
                require(edited not in captures, 'duplicate screenshot')
                captures.add(edited)
            continue
        require(steps['read']['state'] == (folder / 'state.txt').read_text(), 'wrong state')
        if kind == 'pptx':
            audit_title(report, steps, token)
        else:
            verify_state(kind, token, steps['read']['state'])


MAC_READ = 'reopened editor window captured for visual review'


def run_journeys(root, packages, adapter=None):
    directory = root / 'journeys'
    directory.mkdir()
    report = dict(format_version=REPORT_VERSION, sha=os.environ.get('GITHUB_SHA') or os.environ['HARNESS_PILOT_SHA'],
                  run=os.environ.get('GITHUB_RUN_ID', 'local'), attempt=os.environ.get('GITHUB_RUN_ATTEMPT', '1'),
                  packages=packages, round='keep', visual_review='pending', editors={})
    if adapter:
        report.update(source=adapter.source, installed_exe=str(adapter.exe))
    expected = dict(EXPECTED)
    if packages['target'].get('system') == 'macos':
        expected['read'] = MAC_READ
    for kind in EDITORS:
        report['editors'][kind] = dict(token=secrets.token_hex(4),
                                       stages=[dict(step=s, expected=expected[s], outcome='not-run') for s in STEPS])
    path = directory / 'results.json'
    path.write_text(json.dumps(report, indent=2))
    for kind, item in report['editors'].items():
        print('journey', kind, flush=True)
        try:
            exercise(directory / kind, kind, item['token'], packages['target'], item['stages'], adapter)
        finally:
            path.write_text(json.dumps(report, indent=2))
    audit(directory, read(path), packages)


def main(root):
    run_journeys(root, verify_keep(root))


if __name__ == '__main__':
    if sys.argv[1] == '--preflight':
        preflight(Path(sys.argv[2]), Path(sys.argv[3]))
    else:
        main(Path(sys.argv[1]).resolve())
