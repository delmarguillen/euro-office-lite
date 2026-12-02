# test_fetch_release.py FETCH WORK: checks that FETCH (fetch_release.py) only
# leaves a file under the name of the asset when it has the digest the
# release gives. The release is a stand-in whose asset is a local file; no
# network. WORK is an empty folder for the files of the test.
# Exit status: 0 every check passed, 1 otherwise.
import contextlib
import hashlib
import importlib.util
import io
import os
import pathlib
import sys

NAME = 'app_amd64.deb'
CONTENT = b'the package'
GOOD = hashlib.sha256(CONTENT).hexdigest()
BAD = '0' * 64


def load_fetch(path):
    sys.dont_write_bytecode = True
    spec = importlib.util.spec_from_file_location('fetch_release', path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def stand_in_release(url, digest):
    asset = {'name': NAME, 'digest': 'sha256:' + digest, 'browser_download_url': url}
    return lambda repo, tag: {'assets': [asset]}


def run(fetch, url, digest, out):
    """The exit status of fetch_release.py and the path it printed."""
    fetch.read_release = stand_in_release(url, digest)
    printed = io.StringIO()
    status = 0
    try:
        with contextlib.redirect_stdout(printed), contextlib.redirect_stderr(io.StringIO()):
            fetch.main(['fetch_release.py', 'v0', r'_amd64\.deb$', out])
    except SystemExit as stop:
        status = stop.code
    return status, printed.getvalue().strip()


def nothing_left(target):
    return not os.path.exists(target) and not os.path.exists(target + '.part')


def main(fetch_path, work):
    fetch = load_fetch(fetch_path)
    source = os.path.join(work, NAME)
    with open(source, 'wb') as asset:
        asset.write(CONTENT)
    url = pathlib.Path(source).resolve().as_uri()
    out = os.path.join(work, 'out')
    target = os.path.join(out, NAME)

    checks = []
    status, path = run(fetch, url, BAD, out)
    checks.append(('a download with another digest: exit 2, no path, no file',
                   status == 2 and path == '' and nothing_left(target)))

    with open(target, 'wb') as left:
        left.write(b'another package')
    status, path = run(fetch, url, BAD, out)
    checks.append(('a file left with another digest is removed', status == 2 and nothing_left(target)))

    status, path = run(fetch, url, GOOD, out)
    checks.append(('the right digest: exit 0 and the path of the file',
                   status == 0 and path != '' and os.path.samefile(path, target)))

    failed = 0
    for name, ok in checks:
        if ok:
            print('ok   %s' % name)
            continue
        failed += 1
        print('FAIL %s' % name)
    return 1 if failed else 0


sys.exit(main(sys.argv[1], sys.argv[2]))
