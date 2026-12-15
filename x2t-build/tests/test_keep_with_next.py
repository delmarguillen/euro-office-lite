#!/usr/bin/env python3
"""DOCX -> ODT: keep with next (w:keepNext) and keep lines together (w:keepLines).

x2t 10.0.0.169 writes fo:keep-with-next only while the section properties of
the current section are still pending, that is for the first paragraph of a
section, and never for a paragraph style. It never writes fo:keep-together.

The fixtures have, after an optional "Start" paragraph without properties,
"Direct Next", "Direct Lines", "Direct Both" and "Direct Control" with the
properties set on the paragraph, then "Styled Next" ... "Styled Control" with
paragraph styles that set them, then "End". keep-first.docx starts with
"Direct Next"; keep-after-start.docx starts with "Start". Each goes the way of
the app, through Editor.bin, to ODT, again to ODT, and back to DOCX. The check,
on the three files: each Next and Both paragraph keeps with the next one, each
Lines and Both paragraph keeps its lines together, and no other one does.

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
KINDS = {"Next": (True, False), "Lines": (False, True), "Both": (True, True), "Control": (False, False)}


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


def expected(text):
    """(keep with next, keep together) the paragraph TEXT should have."""
    kind = text.split(" ")[-1]
    return KINDS.get(kind, (False, False)) if text.startswith(("Direct ", "Styled ")) else (False, False)


def odt_keeps(odt):
    """(text, keep with next, keep together) of each paragraph, following the parent styles."""
    package = zipfile.ZipFile(odt)
    content = etree.fromstring(package.read("content.xml"))
    styles = {}
    for root in (etree.fromstring(package.read("styles.xml")), content):
        for style in root.iter("{%s}style" % STYLE):
            if style.get("{%s}family" % STYLE) == "paragraph":
                styles[style.get("{%s}name" % STYLE)] = style

    def inherited(name, attribute):
        style = styles.get(name)
        while style is not None:
            properties = style.find("{%s}paragraph-properties" % STYLE)
            if properties is not None and properties.get("{%s}%s" % (FO, attribute)):
                return properties.get("{%s}%s" % (FO, attribute)) == "always"
            style = styles.get(style.get("{%s}parent-style-name" % STYLE))
        return False

    body = content.find(".//{%s}text" % OFFICE)
    return [
        ("".join(p.itertext()), inherited(p.get("{%s}style-name" % TEXT), "keep-with-next"),
         inherited(p.get("{%s}style-name" % TEXT), "keep-together"))
        for p in body.iter("{%s}p" % TEXT, "{%s}h" % TEXT)
    ]


def docx_keeps(docx):
    """(text, keep with next, keep together) of each paragraph, following the based-on styles."""
    package = zipfile.ZipFile(docx)
    styles = {s.get("{%s}styleId" % W): s
              for s in etree.fromstring(package.read("word/styles.xml")).iter("{%s}style" % W)}

    def on(ppr, tag):
        element = ppr.find("{%s}%s" % (W, tag)) if ppr is not None else None
        return None if element is None else element.get("{%s}val" % W, "true") not in ("0", "false")

    def inherited(ppr, tag):
        value = on(ppr, tag)
        style_id = ppr.find("{%s}pStyle" % W).get("{%s}val" % W) \
            if ppr is not None and ppr.find("{%s}pStyle" % W) is not None else None
        while value is None and style_id in styles:
            style = styles[style_id]
            value = on(style.find("{%s}pPr" % W), tag)
            based = style.find("{%s}basedOn" % W)
            style_id = based.get("{%s}val" % W) if based is not None else None
        return bool(value)

    body = etree.fromstring(package.read("word/document.xml")).find("{%s}body" % W)
    result = []
    for p in body.iter("{%s}p" % W):
        ppr = p.find("{%s}pPr" % W)
        text = "".join(t.text or "" for t in p.iter("{%s}t" % W))
        result.append((text, inherited(ppr, "keepNext"), inherited(ppr, "keepLines")))
    return result


def problem(found):
    """"" when every paragraph has the keeps it should, else the paragraphs that do not."""
    wrong = []
    for text, keep_next, keep_together in found:
        if not text:
            continue
        want_next, want_together = expected(text)
        if keep_next != want_next:
            wrong.append(f"{text}: keep-with-next {keep_next}")
        if keep_together != want_together:
            wrong.append(f"{text}: keep-together {keep_together}")
    return "; ".join(wrong)


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="keep-with-next-")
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
        for found in (odt_keeps(first), odt_keeps(second), docx_keeps(final)):
            wrong = problem(found)
            failed += bool(wrong)
            cells.append("ok" if not wrong else f"FAIL {wrong}")
        print(f"| {name} | {' | '.join(cells)} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
