# Builds three ordinary OOXML documents with the features the ODF round trip
# is measured on. Usage: python3 gen_fixtures.py OUT_DIR
import copy
import datetime
import io
import os
import sys

from docx import Document
from docx.enum.section import WD_ORIENT
from docx.enum.table import WD_TABLE_ALIGNMENT
from docx.enum.text import WD_ALIGN_PARAGRAPH, WD_BREAK, WD_COLOR_INDEX
from docx.oxml import OxmlElement, parse_xml
from docx.oxml.ns import nsdecls, qn
from docx.shared import Cm, Pt, RGBColor
from openpyxl import Workbook
from openpyxl.chart import BarChart, Reference
from openpyxl.comments import Comment
from openpyxl.formatting.rule import (CellIsRule, ColorScaleRule, DataBarRule,
                                      FormulaRule, IconSetRule, Rule)
from openpyxl.styles import Alignment, Border, Font, PatternFill, Side
from openpyxl.styles.differential import DifferentialStyle
from openpyxl.workbook.defined_name import DefinedName
from openpyxl.worksheet.datavalidation import DataValidation
from PIL import Image, ImageDraw
from pptx import Presentation
from pptx.chart.data import CategoryChartData
from pptx.enum.chart import XL_CHART_TYPE
from pptx.util import Emu, Inches
from pptx.util import Pt as PPt
from pptx.dml.color import RGBColor as PRGB
from pptx.oxml.ns import qn as pqn

OUT = sys.argv[1]
os.makedirs(OUT, exist_ok=True)


def png(color, label):
    img = Image.new("RGB", (240, 160), color)
    draw = ImageDraw.Draw(img)
    draw.rectangle([20, 20, 220, 140], outline=(0, 0, 0), width=4)
    draw.ellipse([80, 40, 160, 120], fill=(255, 255, 255))
    draw.text((30, 125), label, fill=(0, 0, 0))
    buf = io.BytesIO()
    img.save(buf, "PNG")
    buf.seek(0)
    return buf


# ---------------------------------------------------------------- DOCX

W_NS = nsdecls("w")


def add_tracked_insert(paragraph, text, author="Reviewer A"):
    xml = (f'<w:ins {W_NS} w:id="901" w:author="{author}" w:date="2026-11-30T10:00:00Z">'
           f'<w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:ins>')
    paragraph._p.append(parse_xml(xml))


def add_tracked_delete(paragraph, text, author="Reviewer B"):
    xml = (f'<w:del {W_NS} w:id="902" w:author="{author}" w:date="2026-11-30T11:00:00Z">'
           f'<w:r><w:delText xml:space="preserve">{text}</w:delText></w:r></w:del>')
    paragraph._p.append(parse_xml(xml))


def add_format_change(run, author="Reviewer A"):
    rpr = run._r.get_or_add_rPr()
    change = parse_xml(f'<w:rPrChange {W_NS} w:id="903" w:author="{author}" '
                       f'w:date="2026-11-30T12:00:00Z"><w:rPr/></w:rPrChange>')
    rpr.append(change)


def add_field(paragraph, instr):
    run = paragraph.add_run()
    for kind, text in (("begin", None), (None, instr), ("separate", None), (None, "1"), ("end", None)):
        if kind:
            el = OxmlElement("w:fldChar")
            el.set(qn("w:fldCharType"), kind)
            run._r.append(el)
        elif text == instr:
            el = OxmlElement("w:instrText")
            el.set(qn("xml:space"), "preserve")
            el.text = f" {instr} "
            run._r.append(el)
        else:
            el = OxmlElement("w:t")
            el.text = text
            run._r.append(el)


def add_hyperlink(paragraph, url, text):
    part = paragraph.part
    rid = part.relate_to(url, "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
                         is_external=True)
    xml = (f'<w:hyperlink {W_NS} xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" '
           f'r:id="{rid}"><w:r><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr>'
           f'<w:t>{text}</w:t></w:r></w:hyperlink>')
    paragraph._p.append(parse_xml(xml))


def add_bookmark(paragraph, name):
    paragraph._p.insert(0, parse_xml(f'<w:bookmarkStart {W_NS} w:id="77" w:name="{name}"/>'))
    paragraph._p.append(parse_xml(f'<w:bookmarkEnd {W_NS} w:id="77"/>'))


def shade(cell, fill):
    tcpr = cell._tc.get_or_add_tcPr()
    tcpr.append(parse_xml(f'<w:shd {W_NS} w:val="clear" w:color="auto" w:fill="{fill}"/>'))


def table_borders(table):
    tblpr = table._tbl.tblPr
    sides = "".join(f'<w:{s} w:val="single" w:sz="8" w:space="0" w:color="333333"/>'
                    for s in ("top", "left", "bottom", "right", "insideH", "insideV"))
    tblpr.append(parse_xml(f'<w:tblBorders {W_NS}>{sides}</w:tblBorders>'))


def make_docx(path):
    doc = Document()
    styles = doc.styles
    quote = styles.add_style("EO Quote", 1)
    quote.base_style = styles["Normal"]
    quote.font.italic = True
    quote.font.color.rgb = RGBColor(0x44, 0x55, 0x99)
    quote.paragraph_format.left_indent = Cm(1.5)
    quote.paragraph_format.space_before = Pt(6)
    accent = styles.add_style("EO Accent", 2)
    accent.font.bold = True
    accent.font.color.rgb = RGBColor(0xC0, 0x30, 0x30)

    sec = doc.sections[0]
    sec.header.paragraphs[0].text = "Fidelity header text"
    fp = sec.footer.paragraphs[0]
    fp.text = "Fidelity footer page "
    add_field(fp, "PAGE")

    doc.add_paragraph("Fidelity document title", style="Title")
    doc.add_heading("Heading level one", level=1)
    p = doc.add_paragraph("Plain paragraph with ")
    p.add_run("bold").bold = True
    p.add_run(", ")
    p.add_run("italic").italic = True
    p.add_run(", ")
    r = p.add_run("underlined")
    r.underline = True
    p.add_run(", ")
    r = p.add_run("struck")
    r.font.strike = True
    p.add_run(", ")
    r = p.add_run("red 14pt")
    r.font.color.rgb = RGBColor(0xFF, 0, 0)
    r.font.size = Pt(14)
    p.add_run(", ")
    r = p.add_run("highlighted")
    r.font.highlight_color = WD_COLOR_INDEX.YELLOW
    p.add_run(", ")
    r = p.add_run("Liberation Mono")
    r.font.name = "Liberation Mono"
    p.add_run(" and x")
    r = p.add_run("2")
    r.font.superscript = True
    p.add_run(" plus ")
    p.add_run("accent style", style="EO Accent")
    p.add_run(".")
    add_bookmark(p, "fidelity_mark")

    c = doc.add_paragraph("Centered paragraph.")
    c.alignment = WD_ALIGN_PARAGRAPH.CENTER
    j = doc.add_paragraph("Justified paragraph with 1.5 line spacing and 12 pt after. " * 3)
    j.alignment = WD_ALIGN_PARAGRAPH.JUSTIFY
    j.paragraph_format.line_spacing = 1.5
    j.paragraph_format.space_after = Pt(12)
    rgt = doc.add_paragraph("Right aligned with a first line indent.")
    rgt.alignment = WD_ALIGN_PARAGRAPH.RIGHT
    rgt.paragraph_format.first_line_indent = Cm(1)
    doc.add_paragraph("A quotation in a custom paragraph style.", style="EO Quote")

    doc.add_heading("Lists", level=2)
    doc.add_paragraph("First bullet item", style="List Bullet")
    doc.add_paragraph("Second bullet item", style="List Bullet")
    doc.add_paragraph("Nested bullet item", style="List Bullet 2")
    doc.add_paragraph("Deeper bullet item", style="List Bullet 3")
    doc.add_paragraph("First numbered item", style="List Number")
    doc.add_paragraph("Second numbered item", style="List Number")
    doc.add_paragraph("Nested numbered item", style="List Number 2")
    doc.add_paragraph("Third numbered item", style="List Number")

    doc.add_heading("Table", level=2)
    t = doc.add_table(rows=4, cols=4)
    t.alignment = WD_TABLE_ALIGNMENT.CENTER
    table_borders(t)
    for ri in range(4):
        for ci in range(4):
            t.cell(ri, ci).text = f"Cell {chr(65 + ci)}{ri + 1}"
    for ci in range(4):
        shade(t.cell(0, ci), "D9E2F3")
        t.cell(0, ci).paragraphs[0].runs[0].bold = True
    a = t.cell(1, 0).merge(t.cell(1, 1))
    a.text = "Merged horizontally"
    b = t.cell(2, 3).merge(t.cell(3, 3))
    b.text = "Merged vertically"

    doc.add_heading("Image", level=2)
    doc.add_picture(png((70, 130, 180), "docx image"), width=Cm(6))
    doc.add_paragraph("Caption under the image.")

    doc.add_heading("Review", level=2)
    cp = doc.add_paragraph("This sentence carries ")
    target = cp.add_run("a comment")
    cp.add_run(" on two words.")
    doc.add_comment([target], text="Fidelity comment body", author="Commenter", initials="CM")
    tp = doc.add_paragraph("Tracked: kept text ")
    add_tracked_insert(tp, "inserted text ")
    add_tracked_delete(tp, "deleted text ")
    fr = tp.add_run("format change")
    fr.bold = True
    add_format_change(fr)

    hp = doc.add_paragraph("Link: ")
    add_hyperlink(hp, "https://example.org/fidelity", "example.org")

    pb = doc.add_paragraph("Before page break.")
    pb.add_run().add_break(WD_BREAK.PAGE)
    doc.add_paragraph("After page break.")

    new = doc.add_section()
    new.orientation = WD_ORIENT.LANDSCAPE
    new.page_width, new.page_height = new.page_height, new.page_width
    doc.add_paragraph("Landscape section paragraph.")
    doc.add_paragraph("Closing paragraph of the fidelity document.")
    doc.save(path)


# ---------------------------------------------------------------- XLSX

def make_xlsx(path):
    wb = Workbook()
    ws = wb.active
    ws.title = "Data"
    thin = Side(style="thin", color="333333")
    head_font = Font(bold=True, color="FFFFFF")
    head_fill = PatternFill("solid", fgColor="305496")
    heads = ["Item", "Qty", "Price", "Total", "Date", "Share", "Note"]
    for ci, h in enumerate(heads, start=1):
        cell = ws.cell(row=1, column=ci, value=h)
        cell.font = head_font
        cell.fill = head_fill
        cell.border = Border(top=thin, bottom=thin, left=thin, right=thin)
        cell.alignment = Alignment(horizontal="center")
    rows = [("Apples", 12, 0.5), ("Pears", 7, 0.8), ("Plums", 30, 0.25), ("Figs", 3, 2.4), ("Kiwis", 18, 0.6)]
    for ri, (name, qty, price) in enumerate(rows, start=2):
        ws.cell(row=ri, column=1, value=name)
        ws.cell(row=ri, column=2, value=qty)
        ws.cell(row=ri, column=3, value=price).number_format = '#,##0.00 "€"'
        ws.cell(row=ri, column=4, value=f"=B{ri}*C{ri}").number_format = "#,##0.00"
        ws.cell(row=ri, column=5, value=datetime.date(2026, 11, ri)).number_format = "yyyy-mm-dd"
        ws.cell(row=ri, column=6, value=f"=D{ri}/$D$8").number_format = "0.0%"
        ws.cell(row=ri, column=7, value=f'=IF(B{ri}>10,"many","few")')
    ws["A8"] = "Sum"
    ws["A8"].font = Font(bold=True)
    ws["B8"] = "=SUM(B2:B6)"
    ws["D8"] = "=SUM(D2:D6)"
    ws["A9"] = "Average"
    ws["B9"] = "=AVERAGE(B2:B6)"
    ws["A10"] = "Lookup"
    ws["B10"] = '=VLOOKUP("Figs",A2:C6,3,FALSE)'
    ws["A11"] = "Index/match"
    ws["B11"] = '=INDEX(B2:B6,MATCH("Plums",A2:A6,0))'
    ws["A12"] = "Count if"
    ws["B12"] = '=COUNTIF(B2:B6,">10")'
    ws["A13"] = "Sum ifs"
    ws["B13"] = '=SUMIFS(D2:D6,B2:B6,">5",C2:C6,"<1")'
    ws["A14"] = "Iferror"
    ws["B14"] = "=IFERROR(1/0,\"div0\")"
    ws["A15"] = "Text"
    ws["B15"] = '=CONCATENATE(A2," & ",A3)'
    ws["A16"] = "Round"
    ws["B16"] = "=ROUND(D8/3,2)"
    ws["A17"] = "Other sheet"
    ws["B17"] = "=Rates!B2*2"
    ws["A18"] = "Named"
    ws["B18"] = "=SUM(Quantities)"
    ws["A19"] = "Date math"
    ws["B19"] = "=DATEDIF(E2,E6,\"d\")"
    ws["A20"] = "Merged title over two cells"
    ws.merge_cells("A20:C20")
    ws["A20"].alignment = Alignment(horizontal="center", wrap_text=True)
    ws["A21"] = "Wrapped text that is long enough to wrap inside its cell"
    ws["A21"].alignment = Alignment(wrap_text=True, vertical="top")
    ws.row_dimensions[21].height = 45
    ws.column_dimensions["A"].width = 22
    ws.column_dimensions["G"].width = 14
    ws.freeze_panes = "B2"
    ws["A2"].comment = Comment("Fidelity cell note", "Commenter")
    ws["G2"].hyperlink = "https://example.org/sheet"
    ws.auto_filter.ref = "A1:G6"

    wb.defined_names["Quantities"] = DefinedName("Quantities", attr_text="Data!$B$2:$B$6")

    red = PatternFill("solid", bgColor="FFC7CE")
    ws.conditional_formatting.add("B2:B6", CellIsRule(operator="greaterThan", formula=["10"], fill=red))
    ws.conditional_formatting.add("C2:C6", ColorScaleRule(start_type="min", start_color="F8696B",
                                                          mid_type="percentile", mid_value=50, mid_color="FFEB84",
                                                          end_type="max", end_color="63BE7B"))
    ws.conditional_formatting.add("D2:D6", DataBarRule(start_type="min", end_type="max", color="638EC6"))
    ws.conditional_formatting.add("F2:F6", IconSetRule("3TrafficLights1", "percent", [0, 33, 67]))
    ws.conditional_formatting.add("A2:A6", FormulaRule(formula=['LEN(A2)>4'], font=Font(italic=True, color="9C0006")))
    dup = Rule(type="duplicateValues", dxf=DifferentialStyle(fill=PatternFill("solid", bgColor="FFEB9C")))
    ws.conditional_formatting.add("G2:G6", dup)
    top = Rule(type="top10", rank=2, dxf=DifferentialStyle(font=Font(bold=True)))
    ws.conditional_formatting.add("B2:B6", top)

    dv = DataValidation(type="list", formula1='"many,few,none"', allow_blank=True)
    ws.add_data_validation(dv)
    dv.add("H2:H6")
    dv2 = DataValidation(type="whole", operator="between", formula1="0", formula2="100")
    ws.add_data_validation(dv2)
    dv2.add("B2:B6")

    chart = BarChart()
    chart.title = "Quantities"
    chart.add_data(Reference(ws, min_col=2, min_row=1, max_row=6), titles_from_data=True)
    chart.set_categories(Reference(ws, min_col=1, min_row=2, max_row=6))
    ws.add_chart(chart, "J2")

    rates = wb.create_sheet("Rates")
    rates["A1"] = "Rate"
    rates["B1"] = "Value"
    rates["A2"] = "VAT"
    rates["B2"] = 0.21
    rates["B2"].number_format = "0%"
    rates["A3"] = "Total with VAT"
    rates["B3"] = "=Data!D8*(1+B2)"
    rates.sheet_properties.tabColor = "FF9900"
    wb.save(path)


# ---------------------------------------------------------------- PPTX

P_NS = 'xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"'


def add_transition(slide, inner, speed="med"):
    sld = slide._element
    xml = f'<p:transition {P_NS} spd="{speed}">{inner}</p:transition>'
    el = parse_xml(xml)
    timing = sld.find(pqn("p:timing"))
    ext = sld.find(pqn("p:extLst"))
    anchor = timing if timing is not None else ext
    if anchor is not None:
        anchor.addprevious(el)
    else:
        sld.append(el)


def add_fade_in(slide, shape_id):
    xml = f'''<p:timing {P_NS}><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot">
<p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>
<p:par><p:cTn id="3" fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst>
<p:par><p:cTn id="4" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst>
<p:par><p:cTn id="5" presetID="10" presetClass="entr" presetSubtype="0" fill="hold" nodeType="clickEffect">
<p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst>
<p:set><p:cBhvr><p:cTn id="6" dur="1" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst></p:cTn>
<p:tgtEl><p:spTgt spid="{shape_id}"/></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr>
<p:to><p:strVal val="visible"/></p:to></p:set>
<p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn id="7" dur="500"/><p:tgtEl><p:spTgt spid="{shape_id}"/></p:tgtEl></p:cBhvr></p:animEffect>
</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>
</p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst>
<p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>'''
    sld = slide._element
    ext = sld.find(pqn("p:extLst"))
    el = parse_xml(xml)
    if ext is not None:
        ext.addprevious(el)
    else:
        sld.append(el)


def notes(slide, text):
    slide.notes_slide.notes_text_frame.text = text


# The base deck has speaker notes made by LibreOffice: x2t 10.0.0.169 crashes
# (SIGSEGV) saving an Editor.bin whose notes came from python-pptx's master.
BASE_DECK = os.environ.get("BASE_DECK")


def drop_slides(prs):
    ids = prs.slides._sldIdLst
    for sld in list(ids):
        prs.part.drop_rel(sld.rId)
        ids.remove(sld)


def ph(slide, n):
    return list(slide.placeholders)[n]


def make_pptx(path):
    prs = Presentation(BASE_DECK)
    drop_slides(prs)
    L_TITLE, L_CONTENT, L_ONLY = 1, 2, 4

    s1 = prs.slides.add_slide(prs.slide_layouts[L_TITLE])
    s1.shapes.title.text = "Fidelity slide title"
    ph(s1, 1).text = "Subtitle of the fidelity deck"
    notes(s1, "Speaker notes for slide one")
    add_transition(s1, "<p:fade/>")

    s2 = prs.slides.add_slide(prs.slide_layouts[L_CONTENT])
    s2.shapes.title.text = "Bullets"
    body = ph(s2, 1).text_frame
    body.text = "First level bullet"
    for text, level in (("Second level bullet", 1), ("Third level bullet", 2), ("Back to first level", 0)):
        para = body.add_paragraph()
        para.text = text
        para.level = level
    run = body.paragraphs[0].runs[0]
    run.font.bold = True
    run.font.color.rgb = PRGB(0xC0, 0x30, 0x30)
    notes(s2, "Speaker notes for slide two")
    add_transition(s2, '<p:push dir="u"/>', speed="slow")
    add_fade_in(s2, ph(s2, 1).shape_id)

    s3 = prs.slides.add_slide(prs.slide_layouts[L_ONLY])
    s3.shapes.title.text = "Image and shape"
    s3.shapes.add_picture(png((200, 90, 60), "pptx image"), Inches(1), Inches(1.8), width=Inches(4))
    box = s3.shapes.add_shape(1, Inches(6), Inches(2), Inches(4), Inches(2))
    box.fill.solid()
    box.fill.fore_color.rgb = PRGB(0x30, 0x80, 0x50)
    box.text_frame.text = "Shape with text"
    notes(s3, "Speaker notes for slide three")
    add_transition(s3, '<p:wipe dir="r"/>')

    s4 = prs.slides.add_slide(prs.slide_layouts[L_ONLY])
    s4.shapes.title.text = "Table"
    tbl = s4.shapes.add_table(3, 3, Inches(1), Inches(2), Inches(8), Inches(2)).table
    for r in range(3):
        for c in range(3):
            tbl.cell(r, c).text = f"T{r}{c}"
    tbl.cell(1, 0).merge(tbl.cell(1, 1))
    notes(s4, "Speaker notes for slide four")

    s5 = prs.slides.add_slide(prs.slide_layouts[L_ONLY])
    s5.shapes.title.text = "Chart"
    data = CategoryChartData()
    data.categories = ["North", "South", "East"]
    data.add_series("Sales", (12, 7, 30))
    s5.shapes.add_chart(XL_CHART_TYPE.COLUMN_CLUSTERED, Inches(1), Inches(1.8), Inches(8), Inches(4.5), data)
    tb = s5.shapes.add_textbox(Inches(9.5), Inches(2), Inches(3), Inches(1)).text_frame
    tb.text = "Text box 18pt italic"
    tb.paragraphs[0].runs[0].font.size = PPt(18)
    tb.paragraphs[0].runs[0].font.italic = True
    notes(s5, "Speaker notes for slide five")
    add_transition(s5, "<p:cut/>")
    prs.save(path)


make_docx(os.path.join(OUT, "fidelity.docx"))
make_xlsx(os.path.join(OUT, "fidelity.xlsx"))
make_pptx(os.path.join(OUT, "fidelity.pptx"))
print("ok")
