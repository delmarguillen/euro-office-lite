# Minimal files for what an ODF round trip with our x2t still changes:
# manual page breaks, body placeholders without type and index, time and
# toolbar number formats.
# Usage: python3 gen_odf_gaps.py OUT_DIR
import datetime
import os
import shutil
import sys
import tempfile
import zipfile

from docx import Document
from docx.enum.text import WD_BREAK
from openpyxl import Workbook
from pptx import Presentation

OUT = sys.argv[1]

TIME_FORMATS = [
    (datetime.time(12, 0, 0), "hh:mm:ss"),
    (datetime.time(13, 45, 10), "h:mm:ss AM/PM"),
    (1.25, "[h]:mm:ss"),
    (datetime.time(8, 5), "hh:mm"),
    (datetime.datetime(2026, 12, 7, 14, 30), "dd/mm/yyyy hh:mm"),
    (0.75, "mm:ss"),
    (datetime.time(9, 0), "h:mm"),
]

EURO = "[$€-C0A]"
TOOLBAR_FORMATS = [
    (1234.5, "0.00"),
    (1234.5, "#,##0.00"),
    (1234.5, f'_-* #,##0.00\\ {EURO}_-;\\-* #,##0.00\\ {EURO}_-;_-* "-"??\\ {EURO}_-;_-@_-'),
    (1234.5, f"#,##0.00\\ {EURO}"),
    (1234.5, "[$$-409]#,##0.00"),
    (-1234.5, f"#,##0.00\\ {EURO};[Red]\\-#,##0.00\\ {EURO}"),
    (datetime.date(2026, 12, 7), "m/d/yyyy"),
    (datetime.date(2026, 12, 7), "dd/mm/yyyy"),
    (datetime.date(2026, 12, 7), "[$-F800]dddd, mmmm dd, yyyy"),
    (datetime.date(2026, 12, 7), "d-mmm-yy"),
    (datetime.date(2026, 12, 7), "mmm-yy"),
    (datetime.time(14, 30), "[$-F400]h:mm:ss AM/PM"),
    (0.125, "0.00%"),
    (0.125, "# ?/?"),
    (0.125, "# ??/??"),
    (12345.678, "0.00E+00"),
    ("text", "@"),
    (1234, "#,##0"),
    (0.5, "0%"),
]


def page_break_doc(path, header, next_has_properties, same_run=False):
    """Four paragraphs with a page break at the end of the second one: in a run of
    its own, or with same_run in the run of the text before it."""
    doc = Document()
    if header:
        doc.sections[0].header.paragraphs[0].text = "Header"
        doc.sections[0].footer.paragraphs[0].text = "Footer"
    doc.add_paragraph("One")
    before = doc.add_paragraph()
    text_run = before.add_run("Before")
    break_run = text_run if same_run else before.add_run()
    break_run.add_break(WD_BREAK.PAGE)
    after = doc.add_paragraph("After")
    if next_has_properties:
        after.paragraph_format.space_after = 0
    doc.add_paragraph("End")
    doc.save(path)


def placeholder_deck(path):
    """One "Title and Content" slide, as PowerPoint writes it: <p:ph idx="1"/>."""
    deck = Presentation()
    slide = deck.slides.add_slide(deck.slide_layouts[1])
    slide.shapes.title.text = "Title"
    slide.placeholders[1].text_frame.text = "Body bullet"
    deck.save(path)


def strip_placeholder_index(src, dst):
    """The same deck with the body as LibreOffice exports it: <p:ph/>."""
    work = tempfile.mkdtemp()
    with zipfile.ZipFile(src) as z:
        z.extractall(work)
    for part in ("ppt/slides/slide1.xml", "ppt/slideLayouts/slideLayout2.xml"):
        name = os.path.join(work, part)
        with open(name, encoding="utf-8") as f:
            xml = f.read()
        with open(name, "w", encoding="utf-8") as f:
            f.write(xml.replace('<p:ph idx="1"/>', "<p:ph/>"))
    with zipfile.ZipFile(dst, "w", zipfile.ZIP_DEFLATED) as z:
        for root, _, files in os.walk(work):
            for file in files:
                full = os.path.join(root, file)
                z.write(full, os.path.relpath(full, work))
    shutil.rmtree(work)


def formats_book(path, cases):
    """One cell per format, in column A."""
    book = Workbook()
    sheet = book.active
    sheet.title = "Formats"
    for row, (value, fmt) in enumerate(cases, start=1):
        cell = sheet.cell(row, 1, value)
        cell.number_format = fmt
    book.save(path)


os.makedirs(OUT, exist_ok=True)
page_break_doc(os.path.join(OUT, "page-break-plain.docx"), header=False, next_has_properties=False)
page_break_doc(os.path.join(OUT, "page-break-header.docx"), header=True, next_has_properties=False)
page_break_doc(os.path.join(OUT, "page-break-next-styled.docx"), header=False, next_has_properties=True)
page_break_doc(os.path.join(OUT, "page-break-same-run.docx"), header=False, next_has_properties=False, same_run=True)
placeholder_deck(os.path.join(OUT, "placeholder-idx.pptx"))
strip_placeholder_index(os.path.join(OUT, "placeholder-idx.pptx"), os.path.join(OUT, "placeholder-bare.pptx"))
formats_book(os.path.join(OUT, "time-formats.xlsx"), TIME_FORMATS)
formats_book(os.path.join(OUT, "toolbar-formats.xlsx"), TOOLBAR_FORMATS)
print("ok")
