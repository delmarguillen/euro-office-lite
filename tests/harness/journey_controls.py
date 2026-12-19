"""Replay a successful keep report and exercise negative controls on isolated copies."""
import copy
import shutil
import sys
import tempfile
from pathlib import Path

from journey import EDITORS, audit, read, verify_document, verify_pdf, verify_state
from journey_files import require
from release_identity import verify_package
from release_results import validate_round


def reject(label, expected, check, *args):
    try:
        check(*args)
    except (OSError, ValueError) as error:
        if expected not in str(error):
            raise
        print(f'OK {label}: {expected}')
        return
    raise ValueError(f'negative control unexpectedly passed: {label}')


def controls(root, previous, target, scratch):
    directory = root / 'journeys'
    report = read(directory / 'results.json')
    packages = report['packages']
    validate_round('keep', read(root / 'upgrade.json'))
    verify_package(previous, packages['previous'])
    verify_package(target, packages['target'])
    require(packages['previous']['tag'] == 'v0.18.15-alpha' and
            packages['target']['tag'] == 'v0.18.16-alpha', 'unexpected releases')
    audit(directory, report, packages)
    reject('previous as target', 'unexpected package name', verify_package, previous, packages['target'])
    for i, kind in enumerate(EDITORS):
        folder = directory / kind
        item = report['editors'][kind]
        token = item['token']
        # Keep the input, artifacts and the report read-only during negative controls.
        reason = {'docx': 'expected paragraph', 'xlsx': 'expected 47', 'pptx': 'expected title'}[kind]
        reject(kind + ' lost edit', reason, verify_document, folder / ('original.' + kind), token, True)
        state = (folder / 'state.txt').read_text()
        verify_state(kind, token, state)
        stale = state.replace(token, 'old')
        reject(kind + ' stale editor', 'wrong editor state', verify_state, kind, token, stale)
        pdf = scratch / (kind + '.pdf')
        shutil.copyfile(folder / 'export.pdf', pdf)
        verify_pdf(kind, token, pdf)
        require(pdf.with_suffix('.png').read_bytes() == (folder / 'export.png').read_bytes(),
                'render differs from the current PDF on this machine')
        other = directory / EDITORS[(i+1) % len(EDITORS)] / 'export.pdf'
        shutil.copyfile(other, pdf)
        reject(kind + ' foreign PDF', 'wrong PDF text', verify_pdf, kind, token, pdf)

    for label, reason in [('missing', 'missing or duplicate stage'), ('duplicate', 'missing or duplicate stage'),
                          ('cancelled', 'incomplete docx'), ('same PID', 'wrong editor session'),
                          ('wrong executable', 'wrong binary'), ('wrong file', 'different document path')]:
        altered = copy.deepcopy(report)
        rows = altered['editors']['docx']['stages']
        stages = {s['step']: s for s in rows}
        if label == 'missing':
            rows.pop()
        elif label == 'duplicate':
            rows.append(rows[-1])
        elif label == 'cancelled':
            rows[-1]['outcome'] = 'cancelled'
        elif label == 'same PID':
            stages['open']['pid'] = stages['reopen']['pid']
        elif label == 'wrong executable':
            stages['reopen']['binary_sha256'] = packages['previous']['binary_sha256']
        else:
            stages['reopen']['path'] = 'other.docx'
        reject(label, reason, audit, directory, altered, packages)


if __name__ == '__main__':
    if len(sys.argv) != 4:
        sys.exit('usage: journey_controls.py KEEP_DIR PREVIOUS_DEB TARGET_DEB')
    with tempfile.TemporaryDirectory() as work:
        controls(*(Path(arg) for arg in sys.argv[1:]), Path(work))
