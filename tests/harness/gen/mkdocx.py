# mkdocx.py OUT PARAGRAPHS [VARIANT]: a minimal DOCX, optionally with
# layout measurements or a cut, non-XML or missing main part.
import sys
import zipfile

# A fixed timestamp keeps the output byte for byte the same on every run.
STAMP = (2026, 1, 1, 0, 0, 0)

CONTENT_TYPES = '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>'''

RELS = '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>'''


def paragraph(i, variant):
    text = f'Paragraph {i}: the quick brown fox jumps over the lazy dog.'
    props = ''
    if variant == 'layout':
        props = ('<w:pPr><w:spacing w:before="120" w:after="240" w:line="240" w:lineRule="atLeast"/>'
                 '<w:ind w:left="720" w:right="360" w:firstLine="0"/></w:pPr>')
    return f'<w:p>{props}<w:r><w:t>{text}</w:t></w:r></w:p>'


def document(count, variant):
    body = ''.join(paragraph(i, variant) for i in range(count))
    return ('<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
            f'<w:body>{body}<w:sectPr/></w:body></w:document>')


# What DAMAGE leaves of word/document.xml; None when the part is not written.
def damaged(xml, damage):
    if damage == 'cut':
        return xml[:xml.index('Paragraph 1:')]
    if damage == 'text':
        return 'Paragraph 0: the quick brown fox jumps over the lazy dog.\n'
    if damage == 'missing':
        return None
    return xml


def add(z, name, text):
    z.writestr(zipfile.ZipInfo(name, STAMP), text, zipfile.ZIP_DEFLATED)


out, count = sys.argv[1], int(sys.argv[2])
variant = sys.argv[3] if len(sys.argv) > 3 else ''
main_part = damaged(document(count, variant), variant)
with zipfile.ZipFile(out, 'w') as z:
    add(z, '[Content_Types].xml', CONTENT_TYPES)
    add(z, '_rels/.rels', RELS)
    if main_part is not None:
        add(z, 'word/document.xml', main_part)
