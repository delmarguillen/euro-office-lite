#!/usr/bin/env python3
"""ODS -> XLSX and ODT -> DOCX: styles whose parents form a cycle.

An ODF style whose style:parent-style-name chain leads back to itself (A has
the parent B, B has the parent A) made x2t 10.0.0.169 walk the chain for ever
where it resolves cell properties: opening such an ODS never ends. Paragraph
and text styles with such a cycle were written to DOCX with a w:basedOn cycle.
Patch 0020 (Euro-Office/core#463) drops the parent link that closes the cycle.

The fixtures come from Euro-Office/core#463:
  - style-parent-cycle-cell.ods: cell styles A <-> B (A bold) and C -> D -> E
    -> C, an automatic style ce1 with the parent A, and the cells 1.5 (A), 2.5
    (ce1) and 3.5 (C);
  - style-parent-cycle-paragraph.odt: paragraph styles P1 <-> P2, text styles
    T1 <-> T2, and the paragraphs "Loop start" and "Loop end", with
    "in a span" in T1.
Each is opened the way of the app, through Editor.bin, and saved as XLSX or
DOCX, with a time limit for each step: a conversion that does not end fails.
The checks:
  - XLSX: the three values are there and some cell format is bold;
  - DOCX: the texts and the styles P1 and P2 are there, and no w:basedOn
    chain comes back to a style it has passed.

Usage: test_style_parent_cycle.py X2T_DIR [WORK_DIR]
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
S = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
FORMAT = {"bin": 8192, "docx": 65, "xlsx": 257}
# Each step takes about a second; the cycle made it run until it was stopped.
TIME_LIMIT = 60


def convert(x2t_dir, src, dst):
    """Converts SRC to DST; "" when x2t succeeds in time, else what went wrong."""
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
    try:
        done = subprocess.run([exe, params], cwd=x2t_dir, env=dict(os.environ, LD_LIBRARY_PATH=x2t_dir),
                              capture_output=True, text=True, timeout=TIME_LIMIT)
    except subprocess.TimeoutExpired:
        return f"x2t -> {os.path.basename(dst)}: still running after {TIME_LIMIT} s"
    finally:
        os.remove(params)
    if done.returncode != 0:
        output = (done.stderr + done.stdout).strip()[-200:]
        return f"x2t -> {os.path.basename(dst)}: exit {done.returncode}" + (f" {output}" if output else "")
    return ""


def save_through_bin(x2t_dir, src, dst):
    """Opens SRC as the app does (Editor.bin) and saves it as DST; "" or what went wrong."""
    editor_bin = os.path.join(os.path.dirname(dst), "Editor.bin")
    return convert(x2t_dir, src, editor_bin) or convert(x2t_dir, editor_bin, dst)


def xlsx_problem(xlsx):
    """"" when the values are there and a cell format is bold, else what is wrong."""
    package = zipfile.ZipFile(xlsx)
    sheet = etree.fromstring(package.read("xl/worksheets/sheet1.xml"))
    values = sorted(v.text for v in sheet.iter("{%s}v" % S))
    if values != ["1.5", "2.5", "3.5"]:
        return f"values {values}"
    styles = etree.fromstring(package.read("xl/styles.xml"))
    fonts = styles.findall("{%s}fonts/{%s}font" % (S, S))
    bold = {i for i, font in enumerate(fonts)
            if font.find("{%s}b" % S) is not None and font.find("{%s}b" % S).get("val", "1") in ("1", "true")}
    cell_formats = styles.findall("{%s}cellXfs/{%s}xf" % (S, S))
    if not any(int(xf.get("fontId", "0")) in bold for xf in cell_formats):
        return "no bold cell format"
    return ""


def based_on_cycle(styles):
    """The first w:basedOn chain of word/styles.xml that comes back to a style it has passed, or []."""
    based_on = {}
    for style in styles.iter("{%s}style" % W):
        link = style.find("{%s}basedOn" % W)
        if link is not None:
            based_on[style.get("{%s}styleId" % W)] = link.get("{%s}val" % W)
    for start in based_on:
        seen = []
        style = start
        while style in based_on:
            if style in seen:
                return seen + [style]
            seen.append(style)
            style = based_on[style]
    return []


def docx_problem(docx):
    """"" when the texts and styles are there and there is no w:basedOn cycle, else what is wrong."""
    package = zipfile.ZipFile(docx)
    text = "".join(etree.fromstring(package.read("word/document.xml")).itertext())
    missing = [t for t in ("Loop start", "Loop end", "in a span") if t not in text]
    if missing:
        return f"text {missing} lost"
    styles = etree.fromstring(package.read("word/styles.xml"))
    names = {n.get("{%s}val" % W) for n in styles.iter("{%s}name" % W)}
    if not {"P1", "P2"} <= names:
        return f"style P1 or P2 lost ({sorted(names)})"
    cycle = based_on_cycle(styles)
    if cycle:
        return "w:basedOn cycle " + " -> ".join(cycle)
    return ""


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="style-parent-cycle-")
    failed = 0
    print("| case | result |")
    print("|---|---|")
    for name, ext, check in (("style-parent-cycle-cell.ods", "xlsx", xlsx_problem),
                             ("style-parent-cycle-paragraph.odt", "docx", docx_problem)):
        out = os.path.join(work, name.rsplit(".", 1)[0], "result." + ext)
        os.makedirs(os.path.dirname(out), exist_ok=True)
        problem = save_through_bin(x2t_dir, os.path.join(FIXTURES, name), out) or check(out)
        failed += bool(problem)
        print(f"| {name} -> {ext.upper()} | {'ok' if not problem else 'FAIL ' + problem} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
