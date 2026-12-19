"""Generate the three upgrade inputs and check their contents before and after editing."""
import re
import zipfile
from pathlib import Path
from xml.etree import ElementTree as ET

from gen import mkooxml as oo

NS = {
    'w': 'http://schemas.openxmlformats.org/wordprocessingml/2006/main',
    's': 'http://schemas.openxmlformats.org/spreadsheetml/2006/main',
    'p': 'http://schemas.openxmlformats.org/presentationml/2006/main',
    'a': 'http://schemas.openxmlformats.org/drawingml/2006/main',
}
WORD = 'word/document.xml'
SHEET = 'xl/worksheets/sheet1.xml'
SLIDE = 'ppt/slides/slide1.xml'
WIDTH, HEIGHT = oo.SLIDE_WIDTH, oo.SLIDE_HEIGHT
BOX = (WIDTH // 10, HEIGHT * 3 // 10, WIDTH * 8 // 10, HEIGHT * 4 // 10)


def word(token):
    parts = dict(oo.word_parts(oo.OFFICE + 'wordprocessingml.document.main+xml'))
    parts[WORD] = (oo.XML + f'<w:document xmlns:w="{NS["w"]}"><w:body>'
                   f'<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Reference {token}</w:t></w:r></w:p>'
                   '<w:p><w:r><w:t>Report</w:t></w:r></w:p><w:sectPr/></w:body></w:document>')
    return parts


def sheet(token):
    parts = dict(oo.sheet_parts(oo.KINDS['xlsx'][1]))
    # Center text and numbers alike so the reference and result stay separate in the PDF.
    parts['[Content_Types].xml'] = oo.content_types([
        ('/xl/workbook.xml', oo.KINDS['xlsx'][1]),
        ('/' + SHEET, oo.OFFICE + 'spreadsheetml.worksheet+xml'),
        ('/xl/styles.xml', oo.OFFICE + 'spreadsheetml.styles+xml'),
    ])
    parts['xl/_rels/workbook.xml.rels'] = oo.relationships([
        ('worksheet', 'worksheets/sheet1.xml'), ('styles', 'styles.xml'),
    ])
    parts['xl/styles.xml'] = (oo.XML + f'<styleSheet xmlns="{NS["s"]}">'
        '<fonts count="1"><font><sz val="12"/><name val="Arial"/></font></fonts>'
        '<fills count="2"><fill><patternFill patternType="none"/></fill>'
        '<fill><patternFill patternType="gray125"/></fill></fills>'
        '<borders count="1"><border/></borders>'
        '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>'
        '<cellXfs count="2"><xf xfId="0"/><xf xfId="0" applyAlignment="1">'
        '<alignment horizontal="center"/></xf></cellXfs>'
        '<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>')
    parts[SHEET] = (oo.XML + f'<worksheet xmlns="{NS["s"]}">'
        '<cols><col min="1" max="3" width="18" customWidth="1"/></cols>'
        '<sheetData><row r="1"><c r="A1" s="1"><v>12</v></c>'
        '<c r="B1" s="1"><f>A1*3+7</f><v>43</v></c>'
        f'<c r="C1" s="1" t="inlineStr"><is><t>Ref{token}</t></is></c>'
        '</row></sheetData></worksheet>')
    return parts


def slide(token):
    parts = dict(oo.slide_parts(oo.KINDS['pptx'][1]))
    x, y, width, height = BOX
    title = (f'<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title {token}"/><p:cNvSpPr/>'
             '<p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>'
             f'<p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{width}" cy="{height}"/></a:xfrm>'
             '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>'
             '<p:txBody><a:bodyPr anchor="ctr"/><a:p><a:pPr algn="ctr"/>'
             '<a:r><a:rPr lang="en-US" sz="2400"/><a:t>Title</a:t></a:r></a:p></p:txBody></p:sp>')
    parts[SLIDE] = parts[SLIDE].replace(oo.TEXT_BOX, title)
    return parts


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def one(node, query):
    matches = node.findall(query, NS)
    require(len(matches) == 1, f'expected one {query}, got {len(matches)}')
    return matches[0]


def read_xml(package, name):
    require(package.namelist().count(name) == 1, f'missing or duplicate {name}')
    return ET.fromstring(package.read(name))


def text(node, query):
    return ''.join(t.text or '' for t in node.findall(query, NS))


def check_word(package, token, edited):
    paragraphs = read_xml(package, WORD).findall('w:body/w:p', NS)
    require(len(paragraphs) == 2, 'expected two paragraphs')
    report = 'Report Edit' + token if edited else 'Report'
    for paragraph, expected, bold in zip(paragraphs, ('Reference ' + token, report), (True, False)):
        require(text(paragraph, 'w:r/w:t') == expected, f'expected paragraph {expected!r}')
        for run in paragraph.findall('w:r', NS):
            if not text(run, 'w:t'):
                continue
            flag = run.find('w:rPr/w:b', NS)
            enabled = flag is not None and flag.get('{' + NS['w'] + '}val', '1') in ('1', 'true', 'on')
            require(enabled == bold, f'wrong bold formatting in {expected!r}')


def reference(package, cell):
    if cell.get('t') == 'inlineStr':
        item = one(cell, 's:is')
    else:
        require(cell.get('t') == 's', 'expected a string in C1')
        items = read_xml(package, 'xl/sharedStrings.xml').findall('s:si', NS)
        index = int(one(cell, 's:v').text or '')
        require(0 <= index < len(items), 'invalid shared string in C1')
        item = items[index]
    return text(item, 's:t') + text(item, 's:r/s:t')


def check_sheet(package, token, edited):
    row = one(read_xml(package, SHEET), 's:sheetData/s:row[@r="1"]')
    a, b, c = [one(row, f's:c[@r="{column}1"]') for column in 'ABC']
    require(a.find('s:f', NS) is None and c.find('s:f', NS) is None, 'unexpected formula in A1 or C1')
    require(a.get('t', 'n') == b.get('t', 'n') == 'n', 'expected numbers in A1 and B1')
    operand = 47 if edited else 12
    require(float(one(a, 's:v').text or '') == operand, f'expected {operand} in A1')
    formulas = b.findall('s:f', NS)
    require(len(formulas) == 1 and formulas[0].text == 'A1*3+7', 'wrong or missing formula in B1')
    result = operand * 3 + 7
    require(float(one(b, 's:v').text or '') == result, f'expected cached result {result} in B1')
    require(reference(package, c) == 'Ref' + token, 'wrong reference in C1')


def check_slide(package, token, edited):
    size = one(read_xml(package, 'ppt/presentation.xml'), 'p:sldSz')
    require((int(size.attrib['cx']), int(size.attrib['cy'])) == (WIDTH, HEIGHT), 'wrong slide size')
    shape = one(read_xml(package, SLIDE), 'p:cSld/p:spTree/p:sp')
    if not edited:
        require(one(shape, 'p:nvSpPr/p:cNvPr').get('name') == 'Title ' + token, 'wrong slide token')
    marker = one(shape, 'p:nvSpPr/p:nvPr/p:ph')
    require(marker.get('type') == 'title', 'expected a title placeholder')
    transform = one(shape, 'p:spPr/a:xfrm')
    offset = one(transform, 'a:off')
    extent = one(transform, 'a:ext')
    actual = (int(offset.attrib['x']), int(offset.attrib['y']), int(extent.attrib['cx']), int(extent.attrib['cy']))
    require(all(abs(a - b) <= 1 for a, b in zip(actual, BOX)), 'wrong title geometry')
    body = one(shape, 'p:txBody')
    paragraph = one(body, 'a:p')
    require(one(body, 'a:bodyPr').get('anchor') == 'ctr', 'wrong vertical title alignment')
    require(one(paragraph, 'a:pPr').get('algn') == 'ctr', 'wrong horizontal title alignment')
    expected = 'Title Edit' + token if edited else 'Title'
    require(text(paragraph, 'a:r/a:t') == expected, f'expected title {expected!r}')


FORMATS = {'.docx': (word, check_word), '.xlsx': (sheet, check_sheet), '.pptx': (slide, check_slide)}


def document_format(path, token):
    require(re.fullmatch('[a-f0-9]{8}', token), 'expected an eight-digit lowercase hex token')
    require(path.suffix in FORMATS, f'unsupported document type {path.suffix}')
    return FORMATS[path.suffix]


def make_document(path: Path, token: str):
    generate, _ = document_format(path, token)
    oo.write_package(path, generate(token).items())


def verify_document(path: Path, token: str, edited: bool):
    _, check = document_format(path, token)
    try:
        with zipfile.ZipFile(path) as package:
            check(package, token, edited)
    except (OSError, KeyError, ET.ParseError, zipfile.BadZipFile) as error:
        raise ValueError(f'invalid {path.name}: {error}') from error
