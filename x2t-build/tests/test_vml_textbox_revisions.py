#!/usr/bin/env python3
"""DOCX -> Editor.bin -> DOCX: tracked changes in legacy VML text boxes.

x2t 10.0.0.169 reads w:txbxContent of a legacy VML text box (w:pict > v:shape
> v:textbox, without mc:AlternateContent) with the node based reader, which
skips w:ins, w:del, w:moveFrom and w:moveTo together with their text. Opening
such a document drops a pending insertion of a text box (rejected without a
word) and its pending deletion (accepted without a word); the next save makes
it final. Patch 0023 (Euro-Office/core#312) reads it with CXmlLiteReader.

The fixtures, written by make_fixtures.py, have a body paragraph "BodyLeft
BodyAdded BodyRemoved BodyRight" and two VML text boxes, "BoxA..." and
"BoxB...", the same way; track changes is on in all three:
  - vml-revisions-plain.docx: no revision anywhere;
  - vml-revisions-ins.docx: "...Added" inserted by Test, "...Removed" plain;
  - vml-revisions-both.docx: "...Added" inserted and "...Removed" deleted.
Each is opened the way of the app, through Editor.bin, and saved as DOCX. The
check, on the fixture and on the saved DOCX, for the body and for every
w:txbxContent of each box (the wps:txbx and the VML fallback, whichever x2t
writes, and at least one): the text in order, each piece inserted, deleted or
plain as in EXPECTED, deleted text as w:delText, and each revision by Test on
2026-12-01T00:00:00. In the plain fixture no box and no body has a revision.

Usage: test_vml_textbox_revisions.py X2T_DIR [WORK_DIR]
Needs lxml. Exit code 1 when a check fails.
"""
import os
import sys
import tempfile
import zipfile

from lxml import etree

from test_keep_with_next import FIXTURES, W, save_through_bin

MC = "http://schemas.openxmlformats.org/markup-compatibility/2006"
WPS = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
VML = "urn:schemas-microsoft-com:vml"
AUTHOR, DATE = "Test", "2026-12-01T00:00:00"
PLAIN, INS, DEL = "plain", "ins", "del"
PARTS = ["Body", "BoxA", "BoxB"]


def pieces(prefix, case):
    """[(kind, text)] of the paragraph whose words start with PREFIX in CASE, runs of one kind joined."""
    left, added, removed, right = (prefix + word for word in ("Left", "Added", "Removed", "Right"))
    if case == "plain":
        return [(PLAIN, left + added + removed + right)]
    if case == "ins":
        return [(PLAIN, left), (INS, added), (PLAIN, removed + right)]
    return [(PLAIN, left), (INS, added), (DEL, removed), (PLAIN, right)]


CASES = ["plain", "ins", "both"]
EXPECTED = {case: {part: pieces(part, case) for part in PARTS} for case in CASES}


def revision_of(run):
    """The w:ins or w:del around RUN, None for a plain run; it stops at the text box."""
    for ancestor in run.iterancestors():
        if ancestor.tag in ("{%s}ins" % W, "{%s}del" % W):
            return ancestor
        if ancestor.tag == "{%s}txbxContent" % W:
            return None
    return None


def run_pieces(runs):
    """([(kind, text)], problems) of RUNS in order, runs of one kind joined."""
    joined, problems = [], []
    for run in runs:
        revision = revision_of(run)
        kind = PLAIN if revision is None else etree.QName(revision).localname
        texts = run.findall("{%s}t" % W)
        deleted = run.findall("{%s}delText" % W)
        if kind == DEL and texts:
            problems.append("deleted text in w:t")
        if kind != DEL and deleted:
            problems.append("w:delText outside w:del")
        text = "".join(t.text or "" for t in texts + deleted)
        if not text:
            continue
        if revision is not None:
            date = (revision.get("{%s}date" % W) or "")[:19]
            if (revision.get("{%s}author" % W), date) != (AUTHOR, DATE):
                problems.append(f"{kind} by {revision.get('{%s}author' % W)} on {date}")
        if joined and joined[-1][0] == kind:
            joined[-1] = (kind, joined[-1][1] + text)
        else:
            joined.append((kind, text))
    return joined, problems


def in_box(element):
    return any(a.tag == "{%s}txbxContent" % W for a in element.iterancestors())


def box_kind(content):
    """wps or vml: where this w:txbxContent sits."""
    for ancestor in content.iterancestors():
        if ancestor.tag == "{%s}txbx" % WPS:
            return "wps"
        if ancestor.tag in ("{%s}textbox" % VML, "{%s}Fallback" % MC):
            return "vml"
    return "?"


def found_parts(docx):
    """{part: [(where, pieces, problems)]} of DOCX: the body once, each box once per w:txbxContent."""
    body = etree.fromstring(zipfile.ZipFile(docx).read("word/document.xml")).find("{%s}body" % W)
    found = {part: [] for part in PARTS}
    body_runs = [r for r in body.iter("{%s}r" % W) if not in_box(r)]
    found["Body"].append(("body",) + run_pieces(body_runs))
    for content in body.iter("{%s}txbxContent" % W):
        runs = list(content.iter("{%s}r" % W))
        joined, problems = run_pieces(runs)
        text = "".join(t for _, t in joined)
        part = next((p for p in PARTS[1:] if text.startswith(p)), None)
        if part is None:
            continue
        found[part].append((box_kind(content), joined, problems))
    return found


def problem(docx, case):
    """"" when every part of DOCX is as EXPECTED for CASE, else what differs."""
    wrong = []
    found = found_parts(docx)
    for part in PARTS:
        if not found[part]:
            wrong.append(f"{part} missing")
            continue
        for where, joined, problems in found[part]:
            if joined != EXPECTED[case][part]:
                wrong.append(f"{part} ({where}): {joined}")
            wrong += [f"{part} ({where}): {p}" for p in problems]
    if case == "plain" and box_revisions(docx):
        wrong.append(f"revisions in a box: {box_revisions(docx)}")
    return "; ".join(wrong)


def box_revisions(docx):
    """The revision elements inside the text boxes of DOCX, also those without text."""
    body = etree.fromstring(zipfile.ZipFile(docx).read("word/document.xml")).find("{%s}body" % W)
    tags = {"{%s}%s" % (W, name) for name in ("ins", "del", "moveFrom", "moveTo")}
    return [etree.QName(e).localname for content in body.iter("{%s}txbxContent" % W)
            for e in content.iter() if e.tag in tags]


def kinds(docx):
    """Where the boxes of DOCX sit, for the report: wps, vml or both."""
    found = found_parts(docx)
    return "+".join(sorted({where for part in PARTS[1:] for where, _, _ in found[part]})) or "none"


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="vml-revisions-")
    failed = 0
    print("| case | fixture | saved DOCX | boxes in the saved DOCX |")
    print("|---|---|---|---|")
    for case in CASES:
        name = f"vml-revisions-{case}.docx"
        src = os.path.join(FIXTURES, name)
        saved = os.path.join(work, case, "saved.docx")
        save_through_bin(x2t_dir, src, saved, "open")
        cells = []
        # The fixture too, so that EXPECTED and the fixture cannot drift apart.
        for docx in (src, saved):
            wrong = problem(docx, case)
            failed += bool(wrong)
            cells.append("ok" if not wrong else f"FAIL {wrong}")
        print(f"| {name} | {' | '.join(cells)} | {kinds(saved)} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
