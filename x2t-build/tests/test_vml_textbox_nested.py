#!/usr/bin/env python3
"""DOCX -> Editor.bin -> DOCX: nested content of a legacy VML text box.

Patch 0023 (Euro-Office/core#312) reads w:txbxContent of a legacy VML text box
(w:pict > v:shape > v:textbox) with CXmlLiteReader instead of the node based
reader, so that tracked changes survive. This test looks at the rest of what
such a box can hold, to see whether the new reader loses something the old one
kept: vml-nested-plain.docx has no revision, so it should pass with x2t
without the patch (-own3) as well as with it; if it fails only with the patch,
0023 loses content that x2t kept before. vml-nested-ins.docx has revisions
inside the nested content, which only the patch keeps.

The fixtures, written by make_fixtures.py, have track changes on, a body
paragraph "NestBody" and one VML text box with: the paragraphs "NestFirst"
and "NestSecond", a 2x2 table (Cell11, Cell12 / Cell21, Cell22), a paragraph
"NestPage " with a PAGE field (w:fldSimple), a block content control (w:sdt,
tag NestTag) with "NestControlText", a paragraph with a PNG picture
(relationship rIdImg1 to word/media/nest.png) and the last paragraph
"NestLastWords". In vml-nested-ins.docx "NestAdded" is inserted after
"NestSecond", Cell12 is inserted and "NestGone" is deleted after
"NestControlText", each by Test on 2026-12-01T00:00:00.

Each is opened the way of the app, through Editor.bin, and saved as DOCX. The
check, on the fixture and on the saved DOCX: exactly one box (found by place,
as in test_vml_textbox_revisions.py), and in every branch of it (wps and VML
fallback): the text of each paragraph in order, so their number and the last
one too (the PAGE paragraph only has to start with "NestPage", as the result
of the field may change); one table of two rows of two cells with their
texts; the fields, exactly one PAGE (w:fldSimple or w:instrText); exactly one
w:sdt, tagged NestTag, with its text; exactly one picture whose relationship
is an image relationship to a PNG part of the package; and the revisions: none
in plain, and in ins the three above with their author and date.

Usage: test_vml_textbox_nested.py X2T_DIR [WORK_DIR]
Needs lxml. Exit code 1 when a check fails.
"""
import os
import posixpath
import sys
import tempfile
import zipfile

from lxml import etree

from test_keep_with_next import FIXTURES, W, save_through_bin
from test_vml_textbox_revisions import (DEL, INS, PLAIN, REVISION_TAGS, document_body, kinds, logical_boxes,
                                        representation_problems, run_pieces)

A = "http://schemas.openxmlformats.org/drawingml/2006/main"
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
VML = "urn:schemas-microsoft-com:vml"
REL = "http://schemas.openxmlformats.org/package/2006/relationships"
IMAGE_REL = R + "/image"
PNG = b"\x89PNG\r\n\x1a\n"
CASES = ["plain", "ins"]
FIELD_PARAGRAPH = "NestPage"


def paragraph_texts(case):
    """The text of each paragraph of the box in CASE, in order."""
    second = "NestSecondNestAdded" if case == "ins" else "NestSecond"
    control = "NestControlTextNestGone" if case == "ins" else "NestControlText"
    return ["NestFirst", second, "Cell11", "Cell12", "Cell21", "Cell22", FIELD_PARAGRAPH, control, "",
            "NestLastWords"]


# The paragraphs of "ins" with revisions: [(kind, text)] of their runs, runs of one kind joined.
REVISED = {
    "NestSecondNestAdded": [(PLAIN, "NestSecond"), (INS, "NestAdded")],
    "Cell12": [(INS, "Cell12")],
    "NestControlTextNestGone": [(PLAIN, "NestControlText"), (DEL, "NestGone")],
}
CELLS = [["Cell11", "Cell12"], ["Cell21", "Cell22"]]


def text_of(element):
    return "".join(t.text or "" for t in element.iter("{%s}t" % W, "{%s}delText" % W))


def paragraphs_problem(content, case):
    want = paragraph_texts(case)
    found = [text_of(p) for p in content.iter("{%s}p" % W)]
    if len(found) == len(want) and found[6].startswith(FIELD_PARAGRAPH):
        found[6] = FIELD_PARAGRAPH
    return [] if found == want else [f"paragraphs {found}"]


def table_problem(content):
    tables = content.findall(".//{%s}tbl" % W)
    if len(tables) != 1:
        return [f"{len(tables)} tables"]
    rows = [[text_of(cell) for cell in row.findall("{%s}tc" % W)] for row in tables[0].findall("{%s}tr" % W)]
    return [] if rows == CELLS else [f"table {rows}"]


def field_problem(content):
    """The instruction of each field of CONTENT, from w:fldSimple or from the w:instrText of a paragraph."""
    instructions = [f.get("{%s}instr" % W) or "" for f in content.iter("{%s}fldSimple" % W)]
    for p in content.iter("{%s}p" % W):
        complex_field = "".join(t.text or "" for t in p.iter("{%s}instrText" % W))
        if complex_field.strip():
            instructions.append(complex_field)
    names = [i.split()[0].upper() for i in instructions if i.split()]
    return [] if names == ["PAGE"] else [f"fields {instructions}"]


def control_problem(content, case):
    controls = content.findall(".//{%s}sdt" % W)
    if len(controls) != 1:
        return [f"{len(controls)} content controls"]
    tag = controls[0].find("{%s}sdtPr/{%s}tag" % (W, W))
    want = paragraph_texts(case)[7]
    got = (tag.get("{%s}val" % W) if tag is not None else None, text_of(controls[0]))
    return [] if got == ("NestTag", want) else [f"content control {got}"]


def picture_problem(content, package):
    """The picture of CONTENT: exactly one, through an image relationship of the document to a PNG part."""
    ids = [b.get("{%s}embed" % R) for b in content.iter("{%s}blip" % A)]
    ids += [d.get("{%s}id" % R) for d in content.iter("{%s}imagedata" % VML)]
    if len(ids) != 1:
        return [f"{len(ids)} pictures"]
    rels = etree.fromstring(package.read("word/_rels/document.xml.rels"))
    rel = next((r for r in rels.iter("{%s}Relationship" % REL) if r.get("Id") == ids[0]), None)
    if rel is None:
        return [f"picture {ids[0]} has no relationship"]
    if rel.get("Type") != IMAGE_REL or rel.get("TargetMode") == "External":
        return [f"picture {ids[0]} is a {rel.get('Type')} relationship"]
    target = rel.get("Target")
    part = target.lstrip("/") if target.startswith("/") else posixpath.normpath(posixpath.join("word", target))
    if part not in package.namelist():
        return [f"picture part {part} is not in the package"]
    if not package.read(part).startswith(PNG):
        return [f"picture part {part} is not a PNG"]
    return []


def revisions_problem(content, case):
    revisions = [etree.QName(e).localname for e in content.iter() if e.tag in REVISION_TAGS]
    if case == "plain":
        return [f"revisions {revisions}"] if revisions else []
    wrong = []
    for p in content.iter("{%s}p" % W):
        want = REVISED.get(text_of(p))
        if want is None:
            continue
        joined, problems = run_pieces(list(p.iter("{%s}r" % W)))
        if joined != want:
            wrong.append(f"{text_of(p)}: {joined}")
        wrong += problems
    return wrong


def problem(docx, case):
    """"" when the body and every branch of the one box of DOCX hold what the fixture of CASE holds."""
    package = zipfile.ZipFile(docx)
    body = document_body(docx)
    wrong = []
    body_text = "".join(text_of(r) for r in body.iter("{%s}r" % W)
                        if not any(a.tag == "{%s}txbxContent" % W for a in r.iterancestors()))
    if body_text != "NestBody":
        wrong.append(f"body {body_text!r}")
    boxes = logical_boxes(body)
    if len(boxes) != 1:
        wrong.append(f"{len(boxes)} boxes, not 1")
    for representations in boxes[:1]:
        wrong += representation_problems("box", representations)
        for kind, content, _ in representations:
            if content is None:
                continue
            found = (paragraphs_problem(content, case) + table_problem(content) + field_problem(content)
                     + control_problem(content, case) + picture_problem(content, package)
                     + revisions_problem(content, case))
            wrong += [f"{kind}: {p}" for p in found]
    return "; ".join(wrong)


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="vml-nested-")
    failed = 0
    print("| case | fixture | saved DOCX | branches of the box in the saved DOCX |")
    print("|---|---|---|---|")
    for case in CASES:
        name = f"vml-nested-{case}.docx"
        src = os.path.join(FIXTURES, name)
        saved = os.path.join(work, case, "saved.docx")
        save_through_bin(x2t_dir, src, saved, "open")
        cells = []
        # The fixture too, so that the expected content and the fixture cannot drift apart.
        for docx in (src, saved):
            wrong = problem(docx, case)
            failed += bool(wrong)
            cells.append("ok" if not wrong else f"FAIL {wrong}")
        print(f"| {name} | {' | '.join(cells)} | {kinds(saved)} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
