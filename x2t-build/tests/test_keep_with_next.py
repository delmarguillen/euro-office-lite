#!/usr/bin/env python3
"""DOCX -> ODT: keep with next (w:keepNext) and keep lines together (w:keepLines).

x2t 10.0.0.169 writes fo:keep-with-next only while the section properties of
the current section are still pending, that is for the first paragraph of a
section, and never for a paragraph style. It never writes fo:keep-together.

The fixtures, written by make_fixtures.py, have, after an optional "Start"
paragraph without properties, "Direct Next", "Direct Lines", "Direct Both" and
"Direct Control" with the properties set on the paragraph, then "Styled Next"
... "Styled Control" with paragraph styles that set them, then "Direct Off",
which turns both off on itself under the style Keep Both, and "Styled Off",
whose style Keep Off is based on Keep Both and turns both off, then "End".
keep-first.docx starts with "Direct Next"; keep-after-start.docx starts with
"Start". Each goes the way of the app, through Editor.bin, to ODT, again to ODT,
and back to DOCX. The check, on the fixture and on the three files: the
paragraphs, their styles, the styles and the parent of each style are the ones
of PARAGRAPHS and STYLES, written out by hand, and so is the value of each
property that is set: always or auto in ODT, on or off in DOCX. An off has to
be written, not only be missing, or the paragraph would keep what its style
turns on.

keep-in-table.docx has the style Keep Next on "Outside styled" and, turned off
on the paragraph, on "Outside off"; then a table whose cell has "Cell styled"
and "Cell off" the same way, "Cell direct" with keep with next and no style,
and "Cell plain". In a table x2t writes no on (check bug 65069 in
DocxConverter.cpp), but the off of "Cell off" has to be written: the style is
converted outside any table, so the paragraph would otherwise get keep with
next from it. The check: the keep with next each paragraph of TABLE_KEEP_WITH_NEXT
gets in the end, on the fixture and on the three files.

Usage: test_keep_with_next.py X2T_DIR [WORK_DIR]
Needs lxml. Exit code 1 when a check fails.
"""
import os
import subprocess
import sys
import tempfile
import zipfile
from xml.sax.saxutils import escape

from lxml import etree

FIXTURES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fixtures")
OFFICE = "urn:oasis:names:tc:opendocument:xmlns:office:1.0"
STYLE = "urn:oasis:names:tc:opendocument:xmlns:style:1.0"
TEXT = "urn:oasis:names:tc:opendocument:xmlns:text:1.0"
FO = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
FORMAT = {"bin": 8192, "docx": 65, "odt": 67}
CASES = ["keep-first.docx", "keep-after-start.docx"]


def convert(x2t_dir, src, dst):
    params = dst + ".params.xml"
    with open(params, "w") as f:
        f.write('<?xml version="1.0" encoding="utf-8"?>\n'
                '<TaskQueueDataConvert xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" '
                'xmlns:xsd="http://www.w3.org/2001/XMLSchema">\n'
                f"<m_sFileFrom>{escape(src)}</m_sFileFrom>\n<m_sFileTo>{escape(dst)}</m_sFileTo>\n"
                f"<m_nFormatTo>{FORMAT[dst.rsplit('.', 1)[1]]}</m_nFormatTo>\n"
                f"<m_sTempDir>{escape(os.path.dirname(dst))}</m_sTempDir>\n</TaskQueueDataConvert>")
    exe = os.path.join(x2t_dir, "x2t-x86_64-unknown-linux-gnu")
    if not os.path.exists(exe):
        exe = os.path.join(x2t_dir, "x2t")
    done = subprocess.run([exe, params], cwd=x2t_dir, env=dict(os.environ, LD_LIBRARY_PATH=x2t_dir),
                          capture_output=True, text=True, timeout=300)
    os.remove(params)
    if done.returncode != 0:
        raise SystemExit(f"x2t {src} -> {dst}: exit {done.returncode} {done.stderr}{done.stdout}")


def save_through_bin(x2t_dir, src, dst, step):
    """Opens SRC as the app does (Editor.bin) and saves it as DST."""
    folder = os.path.join(os.path.dirname(dst), step)
    os.makedirs(folder, exist_ok=True)
    editor_bin = os.path.join(folder, "Editor.bin")
    convert(x2t_dir, src, editor_bin)
    convert(x2t_dir, editor_bin, dst)


# What each paragraph and style has to keep, written out by hand from the fixtures, so
# that a paragraph or style that goes missing fails as well as a wrong property. ON
# and OFF are set explicitly (always / auto in ODT, on / val="0" in DOCX); None is
# set nowhere along the style chain. The value is the first one found walking from
# the paragraph up its styles, so an OFF has to be written where it is set and not
# only be missing.
ON, OFF = "on", "off"
ODT_VALUE = {"always": ON, "auto": OFF}
PARAGRAPHS = [
    # text, paragraph style (None for the default one), keep with next, keep together
    ("Direct Next", None, ON, None),
    ("Direct Lines", None, None, ON),
    ("Direct Both", None, ON, ON),
    ("Direct Control", None, None, None),
    ("Styled Next", "Keep Next", ON, None),
    ("Styled Lines", "Keep Lines", None, ON),
    ("Styled Both", "Keep Both", ON, ON),
    ("Styled Control", "Keep Control", None, None),
    # Turns off on itself what Keep Both turns on.
    ("Direct Off", "Keep Both", OFF, OFF),
    # Keep Off is based on Keep Both and turns both off.
    ("Styled Off", "Keep Off", OFF, OFF),
    ("End", None, None, None),
]
STYLES = [
    # name, parent style (None for the default one), keep with next, keep together, on the style itself
    ("Keep Next", None, ON, None),
    ("Keep Lines", None, None, ON),
    ("Keep Both", None, ON, ON),
    ("Keep Control", None, None, None),
    ("Keep Off", "Keep Both", OFF, OFF),
]
CASE_START = {"keep-first.docx": [], "keep-after-start.docx": [("Start", None, None, None)]}
TABLE_CASE = "keep-in-table.docx"
# Keep with next found up the style chain of each paragraph of TABLE_CASE. "Cell direct" is left
# out: its on is in a cell, where x2t does not write it.
TABLE_KEEP_WITH_NEXT = [
    ("Outside styled", ON),
    ("Outside off", OFF),
    ("Cell styled", ON),
    ("Cell off", OFF),
]
DEFAULT_STYLES = {"Normal", "Standard", "Default Paragraph Style"}


def plain(name):
    """The style NAME, None for the default paragraph style."""
    return None if name in DEFAULT_STYLES else name


def odt_keeps(odt):
    """(paragraphs, styles) of ODT as in PARAGRAPHS and STYLES, following the parent styles."""
    package = zipfile.ZipFile(odt)
    content = etree.fromstring(package.read("content.xml"))
    styles, named = {}, []
    for root in (etree.fromstring(package.read("styles.xml")), content):
        for style in root.iter("{%s}style" % STYLE):
            if style.get("{%s}family" % STYLE) == "paragraph":
                styles[style.get("{%s}name" % STYLE)] = style
                if style.getparent().tag == "{%s}styles" % OFFICE:
                    named.append(style)

    def display(style):
        return style.get("{%s}display-name" % STYLE) or style.get("{%s}name" % STYLE)

    def own(style, attribute):
        properties = style.find("{%s}paragraph-properties" % STYLE)
        value = properties.get("{%s}%s" % (FO, attribute)) if properties is not None else None
        return ODT_VALUE.get(value, value)

    def chain(name):
        style = styles.get(name)
        while style is not None:
            yield style
            style = styles.get(style.get("{%s}parent-style-name" % STYLE))

    def first(name, attribute):
        return next((own(s, attribute) for s in chain(name) if own(s, attribute) is not None), None)

    def common(name):
        """The first style of the chain that is not automatic, the paragraph style of the user."""
        return next((plain(display(s)) for s in chain(name) if s in named), None)

    def parent(style):
        found = styles.get(style.get("{%s}parent-style-name" % STYLE))
        return plain(display(found)) if found is not None else None

    body = content.find(".//{%s}text" % OFFICE)
    paragraphs = [("".join(p.itertext()), common(p.get("{%s}style-name" % TEXT)),
                   first(p.get("{%s}style-name" % TEXT), "keep-with-next"),
                   first(p.get("{%s}style-name" % TEXT), "keep-together"))
                  for p in body.iter("{%s}p" % TEXT, "{%s}h" % TEXT)]
    return paragraphs, {display(s): (parent(s), own(s, "keep-with-next"), own(s, "keep-together")) for s in named}


def docx_keeps(docx):
    """(paragraphs, styles) of DOCX as in PARAGRAPHS and STYLES, following the based-on styles."""
    package = zipfile.ZipFile(docx)
    styles = {s.get("{%s}styleId" % W): s for s in etree.fromstring(package.read("word/styles.xml")).iter("{%s}style" % W)
              if s.get("{%s}type" % W) == "paragraph"}

    def name(style_id):
        style = styles.get(style_id)
        return plain(style.find("{%s}name" % W).get("{%s}val" % W)) if style is not None else None

    def own(ppr, tag):
        element = ppr.find("{%s}%s" % (W, tag)) if ppr is not None else None
        if element is None:
            return None
        return OFF if element.get("{%s}val" % W, "true") in ("0", "false", "off") else ON

    def link(element, tag):
        found = element.find("{%s}%s" % (W, tag)) if element is not None else None
        return found.get("{%s}val" % W) if found is not None else None

    def first(ppr, tag):
        value = own(ppr, tag)
        style_id, seen = link(ppr, "pStyle"), set()
        while value is None and style_id in styles and style_id not in seen:
            seen.add(style_id)
            value = own(styles[style_id].find("{%s}pPr" % W), tag)
            style_id = link(styles[style_id], "basedOn")
        return value

    body = etree.fromstring(package.read("word/document.xml")).find("{%s}body" % W)
    paragraphs = []
    for p in body.iter("{%s}p" % W):
        ppr = p.find("{%s}pPr" % W)
        paragraphs.append(("".join(t.text or "" for t in p.iter("{%s}t" % W)), name(link(ppr, "pStyle")),
                           first(ppr, "keepNext"), first(ppr, "keepLines")))
    return paragraphs, {name(i): (name(link(s, "basedOn")), own(s.find("{%s}pPr" % W), "keepNext"),
                                  own(s.find("{%s}pPr" % W), "keepLines"))
                        for i, s in styles.items() if name(i)}


def problem(found, start):
    """"" when FOUND, from odt_keeps or docx_keeps, is the inventory, else what differs."""
    paragraphs, styles = found
    want = start + PARAGRAPHS
    wrong = []
    if [p[0] for p in paragraphs] != [p[0] for p in want]:
        wrong.append(f"paragraphs {[p[0] for p in paragraphs]}")
    else:
        wrong += [f"{w[0]}: {g[1:]} not {w[1:]}" for g, w in zip(paragraphs, want) if g != w]
    for name, *properties in STYLES:
        if name not in styles:
            wrong.append(f"no style {name}")
        elif styles[name] != tuple(properties):
            wrong.append(f"style {name}: {styles[name]} not {tuple(properties)}")
    return "; ".join(wrong)


def table_problem(found):
    """"" when the paragraphs of FOUND keep with next as TABLE_KEEP_WITH_NEXT says, else what differs."""
    paragraphs, _ = found
    keeps = {p[0]: p[2] for p in paragraphs}
    wrong = []
    for text, want in TABLE_KEEP_WITH_NEXT:
        if text not in keeps:
            wrong.append(f"no paragraph {text}")
            continue
        got = keeps[text]
        # An off in the end is a written off or nothing set up the style chain.
        if want == OFF and got in (OFF, None):
            continue
        if got != want:
            wrong.append(f"{text}: keep with next {got} not {want}")
    return "; ".join(wrong)


def save_three(x2t_dir, name, work):
    """The fixture NAME through Editor.bin to ODT, again to ODT and back to DOCX: the three paths."""
    folder = os.path.join(work, name.rsplit(".", 1)[0])
    first, second, final = (os.path.join(folder, f) for f in ("s1.odt", "s2.odt", "final.docx"))
    save_through_bin(x2t_dir, os.path.join(FIXTURES, name), first, "open")
    save_through_bin(x2t_dir, first, second, "reopen")
    save_through_bin(x2t_dir, second, final, "final")
    return first, second, final


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="keep-with-next-")
    failed = 0
    print("| case | fixture | first ODT | second ODT | DOCX from the second ODT |")
    print("|---|---|---|---|---|")
    for name in CASES:
        first, second, final = save_three(x2t_dir, name, work)
        cells = []
        # The fixture too, so that the inventory and the fixture cannot drift apart.
        for found in (docx_keeps(os.path.join(FIXTURES, name)), odt_keeps(first), odt_keeps(second), docx_keeps(final)):
            wrong = problem(found, CASE_START[name])
            failed += bool(wrong)
            cells.append("ok" if not wrong else f"FAIL {wrong}")
        print(f"| {name} | {' | '.join(cells)} |")
    first, second, final = save_three(x2t_dir, TABLE_CASE, work)
    cells = []
    for found in (docx_keeps(os.path.join(FIXTURES, TABLE_CASE)), odt_keeps(first), odt_keeps(second),
                  docx_keeps(final)):
        wrong = table_problem(found)
        failed += bool(wrong)
        cells.append("ok" if not wrong else f"FAIL {wrong}")
    print(f"| {TABLE_CASE} | {' | '.join(cells)} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
