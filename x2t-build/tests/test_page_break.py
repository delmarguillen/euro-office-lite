#!/usr/bin/env python3
"""DOCX -> ODT: a manual page break starts the next paragraph on a new page.

x2t 10.0.0.169 writes a manual page break as <text:soft-page-break/>, which in
ODF only says where the last layout broke the page, and keeps fo:break-before
for the next paragraph only when that paragraph has properties of its own. A
next paragraph without properties lost the break; one with properties got the
break twice when the ODT was opened and saved again: the soft page break
opens a section when the file is read. A page break after text in the same
run was lost in all cases. Patch 0016 fixes it.

The fixtures have four paragraphs, "One", "Before", "After" and "End", and a
page break at the end of "Before": in page-break-plain.docx "After" has no
properties, in page-break-next-styled.docx it has a space after, and in
page-break-same-run.docx the break is in the run of "Before". Each goes the
way of the app, through Editor.bin, to ODT, again to ODT, and back to DOCX.
The checks, on both ODT files:
  - "After" has a paragraph style with fo:break-before="page";
  - no other paragraph has one, and there is no text:soft-page-break;
and on the DOCX: one section, and a page break before "After" only.

Usage: test_page_break.py X2T_DIR [WORK_DIR]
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
STYLE = "urn:oasis:names:tc:opendocument:xmlns:style:1.0"
TEXT = "urn:oasis:names:tc:opendocument:xmlns:text:1.0"
FO = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
FORMAT = {"bin": 8192, "docx": 65, "odt": 67}
CASES = ["page-break-plain.docx", "page-break-next-styled.docx", "page-break-same-run.docx"]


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


def paragraph_styles(*roots):
    """Paragraph styles by name, from the automatic and the common styles."""
    found = {}
    for root in roots:
        for style in root.iter("{%s}style" % STYLE):
            if style.get("{%s}family" % STYLE) == "paragraph":
                found[style.get("{%s}name" % STYLE)] = style
    return found


def breaks_before(style, styles):
    """Whether a paragraph style, or one it inherits from, breaks the page before the paragraph."""
    while style is not None:
        properties = style.find("{%s}paragraph-properties" % STYLE)
        if properties is not None and properties.get("{%s}break-before" % FO):
            return properties.get("{%s}break-before" % FO) == "page"
        style = styles.get(style.get("{%s}parent-style-name" % STYLE))
    return False


def odt_problem(odt):
    """"" when only "After" starts a page and there is no soft page break, else what is wrong."""
    package = zipfile.ZipFile(odt)
    content = etree.fromstring(package.read("content.xml"))
    styles = paragraph_styles(content, etree.fromstring(package.read("styles.xml")))
    body = content.find(".//{%s}text" % "urn:oasis:names:tc:opendocument:xmlns:office:1.0")
    if body.find(".//{%s}soft-page-break" % TEXT) is not None:
        return "text:soft-page-break in the body"
    breaking = [
        "".join(paragraph.itertext())
        for paragraph in body.iter("{%s}p" % TEXT, "{%s}h" % TEXT)
        if breaks_before(styles.get(paragraph.get("{%s}style-name" % TEXT)), styles)
    ]
    if breaking != ["After"]:
        return f"page break before {breaking}"
    return ""


def docx_problem(docx):
    """"" when there is one section and a page break before "After" only, else what is wrong."""
    body = etree.fromstring(zipfile.ZipFile(docx).read("word/document.xml")).find("{%s}body" % W)
    sections = len(body.findall(".//{%s}sectPr" % W))
    if sections != 1:
        return f"{sections} sections"
    breaking = []
    page_break_pending = False
    for paragraph in body.iter("{%s}p" % W):
        text = "".join(t.text or "" for t in paragraph.iter("{%s}t" % W))
        before = paragraph.find("{%s}pPr/{%s}pageBreakBefore" % (W, W))
        if page_break_pending or (before is not None and before.get("{%s}val" % W, "true") not in ("0", "false")):
            breaking.append(text)
        page_break_pending = any(br.get("{%s}type" % W) == "page" for br in paragraph.iter("{%s}br" % W))
    if breaking != ["After"]:
        return f"page break before {breaking}"
    return ""


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="page-break-")
    failed = 0
    print("| case | first ODT | second ODT | DOCX from the second ODT |")
    print("|---|---|---|---|")
    for name in CASES:
        folder = os.path.join(work, name.rsplit(".", 1)[0])
        first, second, final = (os.path.join(folder, f) for f in ("s1.odt", "s2.odt", "final.docx"))
        save_through_bin(x2t_dir, os.path.join(FIXTURES, name), first, "open")
        save_through_bin(x2t_dir, first, second, "reopen")
        save_through_bin(x2t_dir, second, final, "final")
        cells = []
        for problem in (odt_problem(first), odt_problem(second), docx_problem(final)):
            failed += bool(problem)
            cells.append("ok" if not problem else f"FAIL {problem}")
        print(f"| {name} | {' | '.join(cells)} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
