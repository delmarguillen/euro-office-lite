# Two-section documents whose second section starts at a continuous section break.
# The second section keeps the page of the first, or changes one thing of it.
# Usage: python3 gen_sections.py OUT_DIR
import os
import sys

from docx import Document
from docx.enum.section import WD_SECTION
from docx.oxml import OxmlElement
from docx.shared import Mm, Twips

A4 = (Mm(210), Mm(297))


def same_page(section):
    pass


def other_paper(section):
    section.page_width, section.page_height = A4


def other_vertical_margins(section):
    section.top_margin = Twips(2880)
    section.bottom_margin = Twips(2160)


def page_break_before(paragraph):
    ppr = paragraph._p.get_or_add_pPr()
    ppr.append(OxmlElement("w:pageBreakBefore"))


CASES = {
    "continuous-same-page": (same_page, False),
    "continuous-other-paper": (other_paper, False),
    "continuous-other-margins": (other_vertical_margins, False),
    "continuous-page-break": (same_page, True),
}


def write(path, change, page_break):
    doc = Document()
    doc.add_paragraph("Section one, paragraph A")
    doc.add_paragraph("Section one, paragraph B")
    second = doc.add_section(WD_SECTION.CONTINUOUS)
    change(second)
    first = doc.add_paragraph("Section two, paragraph C")
    if page_break:
        page_break_before(first)
    doc.add_paragraph("Section two, paragraph D")
    doc.save(path)


def main():
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    for name, (change, page_break) in CASES.items():
        write(os.path.join(out, name + ".docx"), change, page_break)


if __name__ == "__main__":
    main()
