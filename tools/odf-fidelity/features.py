# Counts what an OOXML file holds, feature by feature, from its XML.
# features(path) -> {feature: value}; values are numbers, strings or sorted lists.
import re
import zipfile
from collections import Counter

from lxml import etree

NS = {
    "w": "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    "a": "http://schemas.openxmlformats.org/drawingml/2006/main",
    "r": "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "s": "http://schemas.openxmlformats.org/spreadsheetml/2006/main",
    "p": "http://schemas.openxmlformats.org/presentationml/2006/main",
    "c": "http://schemas.openxmlformats.org/drawingml/2006/chart",
    "rel": "http://schemas.openxmlformats.org/package/2006/relationships",
    "x14": "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main",
    "mc": "http://schemas.openxmlformats.org/markup-compatibility/2006",
}
W = "{%s}" % NS["w"]


def xml(z, name):
    try:
        return etree.fromstring(z.read(name))
    except KeyError:
        return None


def parts(z, pattern):
    return sorted(n for n in z.namelist() if re.fullmatch(pattern, n))


def text_of(el, tag="w:t"):
    return "".join(t.text or "" for t in el.iterfind(".//" + tag, NS))


# ------------------------------------------------------------------ docx

def docx(path):
    z = zipfile.ZipFile(path)
    doc = xml(z, "word/document.xml")
    styles = xml(z, "word/styles.xml")
    numbering = xml(z, "word/numbering.xml")
    f = {}
    body = doc.find("w:body", NS)
    paras = body.findall(".//w:p", NS)
    texts = [text_of(p) for p in paras]
    f["paragraphs with text"] = sum(1 for t in texts if t.strip())
    f["text (chars)"] = sum(len(t) for t in texts)
    f["_texts"] = [t for t in texts if t.strip()]

    style_names = {}
    style_num = {}
    if styles is not None:
        for s in styles.findall("w:style", NS):
            sid = s.get(W + "styleId")
            name = s.find("w:name", NS)
            style_names[sid] = name.get(W + "val") if name is not None else sid
            if s.find("w:pPr/w:numPr", NS) is not None:
                style_num[sid] = True
        f["styles defined"] = len(styles.findall("w:style", NS))
        f["custom styles kept (EO Quote, EO Accent)"] = sum(
            1 for n in style_names.values() if n in ("EO Quote", "EO Accent"))
    used = Counter()
    listed = 0
    for p in paras:
        ps = p.find("w:pPr/w:pStyle", NS)
        sid = ps.get(W + "val") if ps is not None else None
        if sid:
            used[style_names.get(sid, sid)] += 1
        direct = p.find("w:pPr/w:numPr", NS) is not None
        if direct or style_num.get(sid):
            listed += 1
    f["_paragraph styles used"] = sorted(f"{k}×{v}" for k, v in used.items())
    f["paragraph styles used (distinct)"] = len(used)
    f["heading paragraphs"] = sum(v for k, v in used.items() if k and k.lower().startswith(("heading", "title")))
    f["list paragraphs"] = listed
    if numbering is not None:
        fmts = Counter(l.get(W + "val") for l in numbering.iterfind(".//w:lvl/w:numFmt", NS))
        f["_numbering formats"] = sorted(f"{k}×{v}" for k, v in fmts.items())
    rstyles = Counter(r.get(W + "val") for r in body.iterfind(".//w:rStyle", NS))
    f["runs with a character style"] = sum(rstyles.values())

    def count(tag):
        return len(body.findall(".//" + tag, NS))

    f["bold runs"] = count("w:rPr/w:b")
    f["italic runs"] = count("w:rPr/w:i")
    f["underline runs"] = count("w:rPr/w:u")
    f["strike runs"] = count("w:rPr/w:strike")
    f["colored runs"] = count("w:rPr/w:color")
    f["highlight runs"] = count("w:rPr/w:highlight") + len(
        [s for s in body.iterfind(".//w:rPr/w:shd", NS) if (s.get(W + "fill") or "auto") not in ("auto", "")])
    f["sized runs"] = count("w:rPr/w:sz")
    f["superscript runs"] = len([v for v in body.iterfind(".//w:rPr/w:vertAlign", NS)
                                 if v.get(W + "val") == "superscript"])
    f["Liberation Mono runs"] = len([v for v in body.iterfind(".//w:rPr/w:rFonts", NS)
                                     if v.get(W + "ascii") == "Liberation Mono"])
    jc = Counter(j.get(W + "val") for j in body.iterfind(".//w:pPr/w:jc", NS))
    f["_alignment"] = sorted(f"{k}×{v}" for k, v in jc.items())
    f["first-line indents"] = len([i for i in body.iterfind(".//w:pPr/w:ind", NS) if i.get(W + "firstLine")])

    tables = body.findall(".//w:tbl", NS)
    f["tables"] = len(tables)
    f["table rows"] = count("w:tbl/w:tr")
    f["table cells"] = count("w:tbl/w:tr/w:tc")
    f["horizontal merges (gridSpan)"] = count("w:tcPr/w:gridSpan")
    f["vertical merges (vMerge)"] = count("w:tcPr/w:vMerge")
    f["shaded cells"] = len([s for s in body.iterfind(".//w:tcPr/w:shd", NS)
                             if (s.get(W + "fill") or "auto") != "auto"])
    f["tables with borders"] = sum(1 for t in tables if t.find("w:tblPr/w:tblBorders", NS) is not None
                                   or t.find(".//w:tcBorders", NS) is not None)

    f["images (blip)"] = len(body.findall(".//a:blip", NS))
    f["media files"] = len([n for n in z.namelist() if n.startswith("word/media/")])

    headers = [text_of(xml(z, n)) for n in parts(z, r"word/header\d*\.xml")]
    footers = [xml(z, n) for n in parts(z, r"word/footer\d*\.xml")]
    f["_header texts"] = sorted(set(h for h in headers if h.strip()))
    f["_footer texts"] = sorted(set(text_of(x) for x in footers if text_of(x).strip()))
    page_fields = 0
    for x in footers:
        instr = " ".join(i.text or "" for i in x.iterfind(".//w:instrText", NS))
        instr += " ".join(s.get(W + "instr") or "" for s in x.iterfind(".//w:fldSimple", NS))
        page_fields += instr.count("PAGE")
    f["PAGE fields in footers"] = page_fields

    comments = xml(z, "word/comments.xml")
    f["comments"] = 0 if comments is None else len(comments.findall("w:comment", NS))
    f["_comment texts"] = [] if comments is None else [
        f"{c.get(W + 'author')}: {text_of(c)}" for c in comments.findall("w:comment", NS)]
    f["comment anchors (commentRangeStart)"] = count("w:commentRangeStart")
    f["tracked insertions"] = count("w:ins")
    f["tracked deletions"] = count("w:del")
    f["tracked format changes"] = count("w:rPrChange")
    f["_tracked authors"] = sorted(set(e.get(W + "author") for e in body.iter(W + "ins", W + "del", W + "rPrChange")))
    f["hyperlinks"] = count("w:hyperlink") + len(
        [i for i in body.iterfind(".//w:instrText", NS) if "HYPERLINK" in (i.text or "")])
    f["_bookmarks"] = sorted(b.get(W + "name") for b in body.iterfind(".//w:bookmarkStart", NS)
                             if not b.get(W + "name", "").startswith("_"))
    f["page breaks"] = len([b for b in body.iterfind(".//w:br", NS) if b.get(W + "type") == "page"]) + count(
        "w:pPr/w:pageBreakBefore")
    sects = body.findall(".//w:sectPr", NS)
    f["sections"] = len(sects)
    f["landscape sections"] = len([s for s in sects if (s.find("w:pgSz", NS) is not None and
                                                         s.find("w:pgSz", NS).get(W + "orient") == "landscape")])
    footnotes = xml(z, "word/footnotes.xml")
    f["footnotes"] = 0 if footnotes is None else len(
        [n for n in footnotes.findall("w:footnote", NS) if not n.get(W + "type")])
    return f


# ------------------------------------------------------------------ xlsx

def xlsx(path):
    import openpyxl
    z = zipfile.ZipFile(path)
    wb = openpyxl.load_workbook(path)
    f = {}
    f["_sheets"] = wb.sheetnames
    f["sheets"] = len(wb.sheetnames)
    values, formulas, formats, bold, fills, borders, aligned, wrapped = [], [], Counter(), 0, 0, 0, 0, 0
    cell_formats = []
    for ws in wb.worksheets:
        for row in ws.iter_rows():
            for c in row:
                if c.value is None:
                    continue
                v = c.value
                if isinstance(v, str) and v.startswith("="):
                    formulas.append(f"{ws.title}!{c.coordinate} {v}")
                else:
                    values.append(f"{ws.title}!{c.coordinate} {v!r}")
                if c.number_format != "General":
                    formats[c.number_format] += 1
                    cell_formats.append(f"{ws.title}!{c.coordinate} {c.number_format}")
                bold += bool(c.font and c.font.b)
                fills += bool(c.fill and c.fill.fill_type == "solid")
                borders += bool(c.border and c.border.top and c.border.top.style)
                aligned += bool(c.alignment and c.alignment.horizontal)
                wrapped += bool(c.alignment and c.alignment.wrap_text)
    f["cell values"] = len(values)
    f["_values"] = values
    f["formulas"] = len(formulas)
    f["_formulas"] = formulas
    f["_number formats"] = sorted(f"{k}×{v}" for k, v in formats.items())
    # Sheet, cell and format together: two cells that swap their formats leave the counts above the same.
    f["_number formats by cell"] = sorted(cell_formats)
    f["cells with a number format"] = sum(formats.values())
    f["bold cells"] = bold
    f["filled cells"] = fills
    f["bordered cells"] = borders
    f["aligned cells"] = aligned
    f["wrapped cells"] = wrapped
    f["merged ranges"] = sum(len(ws.merged_cells.ranges) for ws in wb.worksheets)
    f["_column widths A,G"] = [round(wb.worksheets[0].column_dimensions[c].width or 0, 1) for c in "AG"]
    f["freeze panes"] = str(wb.worksheets[0].freeze_panes)
    f["auto filter"] = str(wb.worksheets[0].auto_filter.ref)
    f["tab colors"] = sum(1 for ws in wb.worksheets if ws.sheet_properties.tabColor is not None)
    f["defined names"] = len(list(wb.defined_names.keys()) if hasattr(wb.defined_names, "keys") else wb.defined_names)
    f["comments (notes)"] = sum(1 for ws in wb.worksheets for row in ws.iter_rows() for c in row if c.comment)
    dvs, links = [], 0
    for name in parts(z, r"xl/worksheets/sheet\d+\.xml"):
        sheet = xml(z, name)
        for dv in sheet.iter("{%s}dataValidation" % NS["s"], "{%s}dataValidation" % NS["x14"]):
            formula = " ".join(t.strip() for t in dv.itertext() if t.strip())
            dvs.append(f"{dv.get('type')}:{dv.get('operator') or ''}:{formula}")
        links += len(sheet.findall(".//s:hyperlinks/s:hyperlink", NS))
    f["data validations"] = len(dvs)
    f["_data validations"] = sorted(dvs)
    f["hyperlinks"] = links
    # Conditional formatting from the XML: openpyxl does not read x14 rules.
    types = Counter()
    detail = []
    for name in parts(z, r"xl/worksheets/sheet\d+\.xml"):
        sheet = xml(z, name)
        for rule in sheet.iterfind(".//s:conditionalFormatting/s:cfRule", NS):
            kind = rule.get("type")
            if kind == "cellIs":
                kind += ":" + (rule.get("operator") or "")
            types[kind] += 1
            detail.append(kind + " " + " ".join(t.strip() for t in rule.itertext() if t.strip()))
        for rule in sheet.iterfind(".//x14:conditionalFormatting/x14:cfRule", NS):
            types["x14:" + rule.get("type")] += 1
    f["conditional format rules"] = sum(v for k, v in types.items() if not k.startswith("x14:"))
    f["_conditional formats"] = sorted(f"{k}×{v}" for k, v in types.items())
    f["_conditional format details"] = sorted(detail)
    f["charts"] = len(parts(z, r"xl/charts/chart\d+\.xml"))
    kinds = []
    for name in parts(z, r"xl/charts/chart\d+\.xml"):
        plot = xml(z, name).find(".//c:plotArea", NS)
        kinds += [etree.QName(k).localname + f"/{len(k.findall('c:ser', NS))} series" for k in plot if etree.QName(k).localname.endswith("Chart")]
    f["_chart kinds"] = kinds
    f["_comment texts"] = sorted(f"{ws.title}!{c.coordinate} {c.comment.text.strip()}" for ws in wb.worksheets for row in ws.iter_rows() for c in row if c.comment)
    return f


# ------------------------------------------------------------------ pptx

def pptx(path):
    from pptx import Presentation
    from pptx.enum.shapes import MSO_SHAPE_TYPE
    prs = Presentation(path)
    z = zipfile.ZipFile(path)
    f = {}
    f["slides"] = len(prs.slides)
    f["_slide size"] = [prs.slide_width, prs.slide_height]
    f["layouts"] = len(prs.slide_layouts)
    f["masters"] = len(prs.slide_masters)
    texts, notes, kinds, transitions, anims = [], [], Counter(), [], 0
    bullets, merged = Counter(), 0
    for i, slide in enumerate(prs.slides, start=1):
        for shape in slide.shapes:
            st = shape.shape_type
            if shape.has_chart if hasattr(shape, "has_chart") else False:
                kinds["chart"] += 1
            elif st == MSO_SHAPE_TYPE.PICTURE or (st == MSO_SHAPE_TYPE.PLACEHOLDER and shape.__class__.__name__ == "PlaceholderPicture"):
                kinds["picture"] += 1
            elif shape.has_table if hasattr(shape, "has_table") else False:
                kinds["table"] += 1
                for row in shape.table.rows:
                    for cell in row.cells:
                        merged += cell.is_merge_origin
            elif st == MSO_SHAPE_TYPE.AUTO_SHAPE:
                kinds["autoshape"] += 1
            elif st == MSO_SHAPE_TYPE.TEXT_BOX:
                kinds["text box"] += 1
            elif st == MSO_SHAPE_TYPE.PLACEHOLDER:
                kinds["placeholder"] += 1
            else:
                kinds[str(st)] += 1
            if shape.has_text_frame and shape.text_frame.text.strip():
                texts.append(f"{i}: {shape.text_frame.text.strip()}")
                for para in shape.text_frame.paragraphs:
                    if para.text.strip():
                        bullets[para.level] += 1
        if slide.has_notes_slide:
            t = slide.notes_slide.notes_text_frame.text.strip() if slide.notes_slide.notes_text_frame else ""
            if t:
                notes.append(f"{i}: {t}")
        el = slide._element
        tr = el.find("{%s}transition" % NS["p"])
        if tr is None:
            alt = el.find("{%s}AlternateContent" % NS["mc"])
            if alt is not None:
                tr = alt.find(".//{%s}transition" % NS["p"])
        if tr is not None:
            kids = [etree.QName(k).localname for k in tr]
            transitions.append(f"{i}:{'/'.join(kids) or 'none'}:{tr.get('spd') or tr.get('dur') or ''}")
        anims += len(el.findall(".//{%s}animEffect" % NS["p"])) + len(el.findall(".//{%s}anim" % NS["p"]))
    f["_texts"] = texts
    f["text shapes"] = len(texts)
    f["_shapes"] = sorted(f"{k}×{v}" for k, v in kinds.items())
    f["pictures"] = kinds["picture"]
    f["tables"] = kinds["table"]
    f["merged table cells"] = merged
    f["charts"] = kinds["chart"]
    f["_paragraph levels"] = sorted(f"level {k}×{v}" for k, v in bullets.items())
    f["speaker notes"] = len(notes)
    f["_notes"] = notes
    f["transitions"] = len(transitions)
    f["_transitions"] = transitions
    f["animation effects"] = anims
    f["media files"] = len([n for n in z.namelist() if n.startswith("ppt/media/")])
    return f


def features(path):
    ext = path.rsplit(".", 1)[1].lower()
    return {"docx": docx, "xlsx": xlsx, "pptx": pptx}[ext](path)
