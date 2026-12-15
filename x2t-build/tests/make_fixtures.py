#!/usr/bin/env python3
"""Writes the hand-made fixtures of x2t-build/tests/fixtures again.

Each fixture is a few XML parts written here, zipped with fixed dates, so that
the same script gives the same bytes and a reviewer can read the XML of every
part in one place. Run it only to change or add a fixture, and commit the
result.

Usage: make_fixtures.py [NAME ...]   (all of them without NAME)
"""
import os
import sys
import zipfile

FIXTURES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fixtures")
DATE = (2020, 1, 1, 0, 0, 0)
XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
W_NS = f'xmlns:w="{W}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
REL_NS = "http://schemas.openxmlformats.org/package/2006/relationships"
OFFICE_REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"


def write_zip(name, parts):
    """Writes the fixture NAME with PARTS, a list of (part name, text), in that order."""
    with zipfile.ZipFile(os.path.join(FIXTURES, name), "w", zipfile.ZIP_DEFLATED) as package:
        for part, text in parts:
            # ODF wants its mimetype first and stored.
            info = zipfile.ZipInfo(part, DATE)
            info.compress_type = zipfile.ZIP_STORED if part == "mimetype" else zipfile.ZIP_DEFLATED
            info.external_attr = 0o600 << 16
            package.writestr(info, text.encode("utf-8"))


# DOCX


def docx(name, body, styles):
    """A DOCX with BODY (the w:body content) and STYLES (the w:styles content)."""
    write_zip(name, [
        ("[Content_Types].xml", XML + '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
         '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
         '<Default Extension="xml" ContentType="application/xml"/>'
         '<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
         '<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>'
         "</Types>"),
        ("_rels/.rels", XML + f'<Relationships xmlns="{REL_NS}"><Relationship Id="rId1" '
         f'Type="{OFFICE_REL}/officeDocument" Target="word/document.xml"/></Relationships>'),
        ("word/document.xml", XML + f"<w:document {W_NS}><w:body>{body}"
         '<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1134" w:right="1134" w:bottom="1134" '
         'w:left="1134" w:header="0" w:footer="0" w:gutter="0"/></w:sectPr></w:body></w:document>'),
        ("word/styles.xml", XML + f'<w:styles xmlns:w="{W}">{styles}</w:styles>'),
        ("word/_rels/document.xml.rels", XML + f'<Relationships xmlns="{REL_NS}"><Relationship Id="rId1" '
         f'Type="{OFFICE_REL}/styles" Target="styles.xml"/></Relationships>'),
    ])


def w_p(text, ppr=""):
    return f"<w:p>{f'<w:pPr>{ppr}</w:pPr>' if ppr else ''}<w:r><w:t>{text}</w:t></w:r></w:p>"


def w_style(style_id, name, ppr, based_on="Normal"):
    return (f'<w:style w:type="paragraph" w:customStyle="1" w:styleId="{style_id}"><w:name w:val="{name}"/>'
            f'<w:basedOn w:val="{based_on}"/><w:qFormat/><w:pPr>{ppr}</w:pPr></w:style>')


NEXT, LINES = "<w:keepNext/>", "<w:keepLines/>"
NEXT_OFF, LINES_OFF = '<w:keepNext w:val="0"/>', '<w:keepLines w:val="0"/>'
KEEP_STYLES = ('<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>'
               + w_style("KeepNext", "Keep Next", NEXT) + w_style("KeepLines", "Keep Lines", LINES)
               + w_style("KeepBoth", "Keep Both", NEXT + LINES) + w_style("KeepControl", "Keep Control", "")
               # Turns off what the style it is based on turns on.
               + w_style("KeepOff", "Keep Off", NEXT_OFF + LINES_OFF, based_on="KeepBoth"))
KEEP_BODY = (w_p("Direct Next", NEXT) + w_p("Direct Lines", LINES) + w_p("Direct Both", NEXT + LINES)
             + w_p("Direct Control")
             + w_p("Styled Next", '<w:pStyle w:val="KeepNext"/>') + w_p("Styled Lines", '<w:pStyle w:val="KeepLines"/>')
             + w_p("Styled Both", '<w:pStyle w:val="KeepBoth"/>') + w_p("Styled Control", '<w:pStyle w:val="KeepControl"/>')
             # A paragraph that turns off on itself what its style turns on, and one whose style turns it off.
             + w_p("Direct Off", '<w:pStyle w:val="KeepBoth"/>' + NEXT_OFF + LINES_OFF)
             + w_p("Styled Off", '<w:pStyle w:val="KeepOff"/>')
             + w_p("End"))


def keep_fixtures():
    docx("keep-first.docx", KEEP_BODY, KEEP_STYLES)
    docx("keep-after-start.docx", w_p("Start") + KEEP_BODY, KEEP_STYLES)


GROUPS = {
    "keep": keep_fixtures,
}


def main():
    names = sys.argv[1:] or list(GROUPS)
    for name in names:
        GROUPS[name]()


if __name__ == "__main__":
    main()
