#!/usr/bin/env python3
"""DOCX -> ODT: the cached result of a field must end up inside the field element.

x2t 10.0.0.169 opens the ODF element of a complex field (w:fldChar) with the
run that follows the separator. A result that shares its run with a field
character is written before the element, as plain text:

    <text:span>1<text:page-number text:select-page="current"/></text:span>

A reader shows the stale text next to the live field ("page 11"). The editor
merges runs with equal formatting, so its Editor.bin has fields in this form.

Each case is a footer with "page " and one field, split into runs in a
different way. It is converted DOCX -> ODT and DOCX -> Editor.bin -> ODT (the
path of the app) and passes when the footer of every master page reads
"page " followed by the field element with its result inside.

Usage: test_page_field.py X2T_DIR [WORK_DIR]
Needs python-docx and lxml. Exit code 1 when a case fails.
"""
import os
import subprocess
import sys
import tempfile
import zipfile
from xml.sax.saxutils import escape

from docx import Document
from docx.oxml import parse_xml
from docx.oxml.ns import nsdecls
from lxml import etree

W = nsdecls("w")
TEXT = "urn:oasis:names:tc:opendocument:xmlns:text:1.0"
STYLE = "urn:oasis:names:tc:opendocument:xmlns:style:1.0"
FORMAT = {"bin": 8192, "odt": 67}

BEGIN = '<w:fldChar w:fldCharType="begin"/>'
SEPARATE = '<w:fldChar w:fldCharType="separate"/>'
END = '<w:fldChar w:fldCharType="end"/>'
NO_PROOF = "<w:rPr><w:noProof/></w:rPr>"


def run(inner):
    return f"<w:r {W}>{inner}</w:r>"


def instr(code):
    return f'<w:instrText xml:space="preserve"> {code} </w:instrText>'


def result(text):
    return f"<w:t>{text}</w:t>"


PAGE, ONE = instr("PAGE"), result("1")

# name: (runs of the field, ODF element, cached result)
CASES = {
    "each piece in its own run (Word)": ([run(BEGIN), run(PAGE), run(SEPARATE), run(ONE), run(END)], "page-number", "1"),
    "as Word, noProof on the result": ([run(BEGIN), run(PAGE), run(SEPARATE), run(NO_PROOF + ONE), run(END)], "page-number", "1"),
    "result in its own run, markers grouped": ([run(BEGIN + PAGE + SEPARATE), run(ONE), run(END)], "page-number", "1"),
    "fldSimple": ([f'<w:fldSimple {W} w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple>'], "page-number", "1"),
    "whole field in one run": ([run(BEGIN + PAGE + SEPARATE + ONE + END)], "page-number", "1"),
    "result with the separator": ([run(BEGIN), run(PAGE), run(SEPARATE + ONE), run(END)], "page-number", "1"),
    "result with the end": ([run(BEGIN + PAGE + SEPARATE), run(ONE + END)], "page-number", "1"),
    "result split, first part with the separator": ([run(BEGIN + PAGE + SEPARATE + ONE), run(result("2") + END)], "page-number", "12"),
    "NUMPAGES in one run": ([run(BEGIN + instr("NUMPAGES") + SEPARATE + result("7") + END)], "page-count", "7"),
}


def make_docx(path, pieces):
    doc = Document()
    paragraph = doc.sections[0].footer.paragraphs[0]
    paragraph.add_run("page ")
    for piece in pieces:
        paragraph._p.append(parse_xml(piece))
    doc.add_paragraph("Body")
    doc.save(path)


def convert(x2t_dir, src, dst):
    work = os.path.dirname(dst)
    params = dst + ".params.xml"
    with open(params, "w") as f:
        f.write('<?xml version="1.0" encoding="utf-8"?>\n'
                '<TaskQueueDataConvert xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" '
                'xmlns:xsd="http://www.w3.org/2001/XMLSchema">\n'
                f"<m_sFileFrom>{escape(src)}</m_sFileFrom>\n<m_sFileTo>{escape(dst)}</m_sFileTo>\n"
                f"<m_nFormatTo>{FORMAT[dst.rsplit('.', 1)[1]]}</m_nFormatTo>\n"
                f"<m_sTempDir>{escape(work)}</m_sTempDir>\n</TaskQueueDataConvert>")
    exe = os.path.join(x2t_dir, "x2t-x86_64-unknown-linux-gnu")
    if not os.path.exists(exe):
        exe = os.path.join(x2t_dir, "x2t")
    done = subprocess.run([exe, params], cwd=x2t_dir, env=dict(os.environ, LD_LIBRARY_PATH=x2t_dir),
                          capture_output=True, text=True, timeout=300)
    os.remove(params)
    if done.returncode != 0:
        raise SystemExit(f"x2t {src} -> {dst}: exit {done.returncode} {done.stderr}{done.stdout}")


def footers(odt):
    root = etree.fromstring(zipfile.ZipFile(odt).read("styles.xml"))
    return root.findall(".//{%s}footer" % STYLE)


def check(odt, element, expected):
    """Returns "" when every footer is right, else what the first wrong one holds."""
    found = footers(odt)
    if not found:
        return "no footer"
    for footer in found:
        fields = footer.findall(".//{%s}%s" % (TEXT, element))
        whole = "".join(footer.itertext())
        inside = "".join("".join(f.itertext()) for f in fields)
        if len(fields) != 1 or inside != expected or whole != "page " + expected:
            xml = etree.tostring(footer, encoding="unicode")
            return xml[xml.find(">") + 1:xml.rfind("<")].replace(f' xmlns:text="{TEXT}"', "")
    return ""


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="page-field-")
    failed = 0
    print("| case | DOCX -> ODT | DOCX -> Editor.bin -> ODT |")
    print("|---|---|---|")
    for number, (name, (pieces, element, expected)) in enumerate(CASES.items(), start=1):
        folder = os.path.join(work, f"case{number}")
        os.makedirs(os.path.join(folder, "bin"), exist_ok=True)
        source = os.path.join(folder, "source.docx")
        make_docx(source, pieces)
        direct = os.path.join(folder, "direct.odt")
        convert(x2t_dir, source, direct)
        editor_bin = os.path.join(folder, "bin", "Editor.bin")
        convert(x2t_dir, source, editor_bin)
        through_bin = os.path.join(folder, "through-bin.odt")
        convert(x2t_dir, editor_bin, through_bin)
        cells = []
        for odt in (direct, through_bin):
            wrong = check(odt, element, expected)
            failed += bool(wrong)
            cells.append("ok" if not wrong else "FAIL `" + wrong.replace("|", "\\|") + "`")
        print(f"| {name} | {cells[0]} | {cells[1]} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
