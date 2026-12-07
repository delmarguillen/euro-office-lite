# Extra fixtures for the ODF fixes of Euro-Office (two sections, a Word-style PAGE field, number formats).
# Usage: python3 gen_extra.py OUT_DIR
import os, sys
from docx import Document
from docx.enum.section import WD_ORIENT, WD_SECTION
from docx.oxml import OxmlElement
from docx.oxml.ns import qn
from openpyxl import Workbook

OUT = sys.argv[1]
os.makedirs(OUT, exist_ok=True)


def word_field(paragraph, instr, result="1"):
    """A field as Word writes it: begin, instrText, separate, result and end, each in its own run."""
    def run(child):
        r = OxmlElement("w:r")
        r.append(child)
        paragraph._p.append(r)
    for kind in ("begin", None, "separate", "RESULT", "end"):
        if kind in ("begin", "separate", "end"):
            el = OxmlElement("w:fldChar")
            el.set(qn("w:fldCharType"), kind)
        elif kind is None:
            el = OxmlElement("w:instrText")
            el.set(qn("xml:space"), "preserve")
            el.text = f" {instr} "
        else:
            el = OxmlElement("w:t")
            el.text = result
        run(el)


def landscape(sec):
    sec.orientation = WD_ORIENT.LANDSCAPE
    w, h = sec.page_width, sec.page_height
    if w < h:
        sec.page_width, sec.page_height = h, w


def two_sections(path, second_landscape=False, own_header=False):
    doc = Document()
    s1 = doc.sections[0]
    s1.header.paragraphs[0].text = "Header of section one"
    fp = s1.footer.paragraphs[0]
    fp.add_run("Footer one page ")
    word_field(fp, "PAGE")
    doc.add_paragraph("First section, paragraph A")
    doc.add_paragraph("First section, paragraph B")
    s2 = doc.add_section(WD_SECTION.NEW_PAGE)
    if second_landscape:
        landscape(s2)
    if own_header:
        s2.header.is_linked_to_previous = False
        s2.header.paragraphs[0].text = "Header of section two"
        s2.footer.is_linked_to_previous = False
        s2.footer.paragraphs[0].text = "Footer of section two"
    doc.add_paragraph("Second section, paragraph C")
    doc.add_paragraph("Second section, paragraph D")
    doc.save(path)


def page_field(path):
    doc = Document()
    sec = doc.sections[0]
    sec.header.paragraphs[0].text = "Single section header"
    fp = sec.footer.paragraphs[0]
    fp.add_run("page ")
    word_field(fp, "PAGE")
    doc.add_paragraph("Single section body")
    doc.save(path)


FORMATS = ["0.0%", "0%", "0.00%", "0.00", "#,##0.00", '#,##0.00\\ [$€-407]', "[$$-409]#,##0.00",
           "hh:mm:ss", "yyyy-mm-dd", "# ?/?", "0.00E+00", '#,##0.00 "€"']


def numfmt(path):
    wb = Workbook()
    ws = wb.active
    ws.title = "Formats"
    for i, fmt in enumerate(FORMATS, start=1):
        ws.cell(row=i, column=1, value=fmt)
        c = ws.cell(row=i, column=2, value=0.125 if "%" in fmt else (0.5 if "h" in fmt else (45000 if "y" in fmt else 1234.5)))
        c.number_format = fmt
    wb.save(path)


def pct(path):
    wb = Workbook()
    ws = wb.active
    ws["A1"] = 0.125
    ws["A1"].number_format = "0.0%"
    ws["A2"] = 0.125
    ws["A2"].number_format = "0%"
    ws["A3"] = 0.125
    ws["A3"].number_format = "0.00%"
    wb.save(path)


two_sections(os.path.join(OUT, "two-sections-portrait.docx"))
two_sections(os.path.join(OUT, "two-sections-landscape.docx"), second_landscape=True)
two_sections(os.path.join(OUT, "two-sections-own-header.docx"), second_landscape=True, own_header=True)
page_field(os.path.join(OUT, "page-field-word.docx"))
numfmt(os.path.join(OUT, "numfmt.xlsx"))
pct(os.path.join(OUT, "pct.xlsx"))
