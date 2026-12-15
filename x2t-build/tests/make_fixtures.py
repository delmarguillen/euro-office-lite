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


# PPTX themes


A_NS = "http://schemas.openxmlformats.org/drawingml/2006/main"
# Colours no default theme of x2t has, one set for the slides and one for the notes,
# so that a test can tell which theme a master ended up with.
THEMES = {
    "ppt/theme/theme1.xml": ("Slide Theme", ["10203A", "F1F2E3", "203040", "E4E5D6",
                                             "C00001", "C00002", "C00003", "C00004", "C00005", "C00006", "C00007", "C00008"]),
    "ppt/theme/theme2.xml": ("Notes Theme", ["0A1020", "E3F1F2", "402030", "D6E4E5",
                                             "00C001", "00C002", "00C003", "00C004", "00C005", "00C006", "00C007", "00C008"]),
}
COLOUR_SLOTS = ["dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
                "hlink", "folHlink"]


def recolour_themes(name):
    """Gives the themes of the fixture NAME the names and colours of THEMES; the rest stays as it is."""
    import re
    path = os.path.join(FIXTURES, name)
    with zipfile.ZipFile(path) as package:
        parts = [(info, package.read(info.filename)) for info in package.infolist()]
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as package:
        for info, data in parts:
            if info.filename in THEMES:
                theme_name, colours = THEMES[info.filename]
                scheme = "".join(f'<a:{slot}><a:srgbClr val="{colour}"/></a:{slot}>'
                                 for slot, colour in zip(COLOUR_SLOTS, colours))
                text = data.decode("utf-8")
                text = re.sub(r'(<a:theme [^>]*\bname=")[^"]*"', r'\g<1>' + theme_name + '"', text, count=1)
                text = re.sub(r"<a:clrScheme [^>]*>.*?</a:clrScheme>",
                              f'<a:clrScheme name="{theme_name} Colours">{scheme}</a:clrScheme>', text, count=1, flags=re.S)
                data = text.encode("utf-8")
            package.writestr(info, data)


def notes_fixtures():
    # Made once by python-pptx 1.0 ("Title and Content" slide with notes); only its themes are rewritten here.
    recolour_themes("notes-python-pptx.pptx")


GROUPS = {
    "keep": keep_fixtures,
    "notes": notes_fixtures,
}


def main():
    names = sys.argv[1:] or list(GROUPS)
    for name in names:
        GROUPS[name]()


if __name__ == "__main__":
    main()
