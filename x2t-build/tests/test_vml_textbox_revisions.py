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
Each is opened the way of the app, through Editor.bin, and saved as DOCX.

The boxes are found by their place, not by their text: each w:pict, w:drawing
or mc:AlternateContent of the body that is not inside a text box is one box,
in the order of the document, and there have to be exactly two, BoxA and BoxB.
The w:txbxContent of a box are grouped by branch: wps for mc:Choice or
w:drawing, vml for mc:Fallback or w:pict. A box needs at least one, at most
one of each kind, none of another kind and no branch without its
w:txbxContent, and every one of them is checked. The check, on the fixture and
on the saved DOCX, for the body and for every w:txbxContent of each box: the
text in order, each piece inserted, deleted or plain as in EXPECTED, deleted
text as w:delText, and each revision by Test on 2026-12-01T00:00:00. In the
plain fixture no box has a revision.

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
AUTHOR, DATE = "Test", "2026-12-01T00:00:00"
PLAIN, INS, DEL = "plain", "ins", "del"
BOXES = ["BoxA", "BoxB"]
REVISION_TAGS = {"{%s}%s" % (W, name) for name in ("ins", "del", "moveFrom", "moveTo")}


def pieces(prefix, case):
    """[(kind, text)] of the paragraph whose words start with PREFIX in CASE, runs of one kind joined."""
    left, added, removed, right = (prefix + word for word in ("Left", "Added", "Removed", "Right"))
    if case == "plain":
        return [(PLAIN, left + added + removed + right)]
    if case == "ins":
        return [(PLAIN, left), (INS, added), (PLAIN, removed + right)]
    return [(PLAIN, left), (INS, added), (DEL, removed), (PLAIN, right)]


CASES = ["plain", "ins", "both"]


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


def own_contents(branch):
    """The w:txbxContent of BRANCH that are not inside another w:txbxContent of it."""
    found = []
    for content in branch.iter("{%s}txbxContent" % W):
        between = []
        for ancestor in content.iterancestors():
            if ancestor is branch:
                break
            between.append(ancestor)
        if not any(a.tag == "{%s}txbxContent" % W for a in between):
            found.append(content)
    return found


def branches(box):
    """[(kind, branch)] of BOX: the mc:Choice and mc:Fallback of an mc:AlternateContent, else BOX itself."""
    if box.tag == "{%s}pict" % W:
        return [("vml", box)]
    if box.tag == "{%s}drawing" % W:
        return [("wps", box)]
    kinds = {"{%s}Choice" % MC: "wps", "{%s}Fallback" % MC: "vml"}
    return [(kinds.get(child.tag, etree.QName(child).localname), child) for child in box]


def logical_boxes(body):
    """[[(kind, w:txbxContent or None)]] of BODY: one list per box, in order, one entry per branch."""
    tags = ("{%s}pict" % W, "{%s}drawing" % W, "{%s}AlternateContent" % MC)
    boxes = []
    for element in body.iter(*tags):
        if in_box(element):
            continue
        if any(a.tag == "{%s}AlternateContent" % MC for a in element.iterancestors()):
            continue
        representations = []
        for kind, branch in branches(element):
            contents = own_contents(branch)
            if len(contents) != 1:
                representations.append((kind, None, f"{len(contents)} w:txbxContent"))
                continue
            representations.append((kind, contents[0], ""))
        boxes.append(representations)
    return boxes


def representation_problems(name, representations):
    """What is wrong with the branches of the box NAME, before their content is checked."""
    kinds = [kind for kind, _, _ in representations]
    wrong = [f"{name}: {kind} branch with {problem}" for kind, _, problem in representations if problem]
    if not kinds:
        wrong.append(f"{name}: no branch")
    unknown = [kind for kind in kinds if kind not in ("wps", "vml")]
    if unknown:
        wrong.append(f"{name}: branches {unknown}")
    duplicated = sorted({kind for kind in kinds if kinds.count(kind) > 1})
    if duplicated:
        wrong.append(f"{name}: more than one {duplicated} branch")
    return wrong


def document_body(docx):
    return etree.fromstring(zipfile.ZipFile(docx).read("word/document.xml")).find("{%s}body" % W)


def problem(docx, case):
    """"" when the body and every branch of both boxes of DOCX are as pieces() says for CASE, else what differs."""
    body = document_body(docx)
    wrong = []
    body_runs = [r for r in body.iter("{%s}r" % W) if not in_box(r)]
    joined, problems = run_pieces(body_runs)
    if joined != pieces("Body", case):
        wrong.append(f"Body: {joined}")
    wrong += [f"Body: {p}" for p in problems]
    boxes = logical_boxes(body)
    if len(boxes) != len(BOXES):
        wrong.append(f"{len(boxes)} boxes, not {len(BOXES)}")
    for name, representations in zip(BOXES, boxes):
        wrong += representation_problems(name, representations)
        for kind, content, _ in representations:
            if content is None:
                continue
            joined, problems = run_pieces(list(content.iter("{%s}r" % W)))
            if joined != pieces(name, case):
                wrong.append(f"{name} ({kind}): {joined}")
            wrong += [f"{name} ({kind}): {p}" for p in problems]
            revisions = [etree.QName(e).localname for e in content.iter() if e.tag in REVISION_TAGS]
            if case == "plain" and revisions:
                wrong.append(f"{name} ({kind}): revisions {revisions}")
    return "; ".join(wrong)


def kinds(docx):
    """The branches of each box of DOCX, for the report."""
    boxes = logical_boxes(document_body(docx))
    return ", ".join("+".join(sorted(kind for kind, _, _ in box)) for box in boxes) or "none"


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="vml-revisions-")
    failed = 0
    print("| case | fixture | saved DOCX | branches of the boxes in the saved DOCX |")
    print("|---|---|---|---|")
    for case in CASES:
        name = f"vml-revisions-{case}.docx"
        src = os.path.join(FIXTURES, name)
        saved = os.path.join(work, case, "saved.docx")
        save_through_bin(x2t_dir, src, saved, "open")
        cells = []
        # The fixture too, so that the expected pieces and the fixture cannot drift apart.
        for docx in (src, saved):
            wrong = problem(docx, case)
            failed += bool(wrong)
            cells.append("ok" if not wrong else f"FAIL {wrong}")
        print(f"| {name} | {' | '.join(cells)} | {kinds(saved)} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
