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


def write_zip(name, parts, date=DATE):
    """Writes the fixture NAME (or an absolute path) with PARTS, a list of (part name, text), in that order."""
    with zipfile.ZipFile(os.path.join(FIXTURES, name), "w", zipfile.ZIP_DEFLATED) as package:
        for part, text in parts:
            # ODF wants its mimetype first and stored.
            info = zipfile.ZipInfo(part, date)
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


# ODF style parents


ODF_NS = ('xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" '
          'xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" '
          'xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" '
          'xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" '
          'xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" office:version="1.3"')


def odt(name, body, styles, date):
    mime = "application/vnd.oasis.opendocument.text"
    head = '<?xml version="1.0" encoding="UTF-8"?>\n'
    write_zip(name, [
        ("mimetype", mime),
        ("META-INF/manifest.xml", head + '<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" '
         'manifest:version="1.3">\n'
         f' <manifest:file-entry manifest:full-path="/" manifest:media-type="{mime}"/>\n'
         ' <manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>\n'
         ' <manifest:file-entry manifest:full-path="styles.xml" manifest:media-type="text/xml"/>\n'
         "</manifest:manifest>\n"),
        ("content.xml", head + f"<office:document-content {ODF_NS}>\n <office:body><office:text>\n{body}"
         " </office:text></office:body>\n</office:document-content>\n"),
        ("styles.xml", head + f"<office:document-styles {ODF_NS}>\n <office:styles>\n{styles} </office:styles>\n"
         ' <office:master-styles><style:master-page style:name="Standard"/></office:master-styles>\n'
         "</office:document-styles>\n"),
    ], date)


def odf_style(name, family, parent, properties):
    parent = f' style:parent-style-name="{parent}"' if parent else ""
    return (f'  <style:style style:name="{name}" style:family="{family}"{parent}>'
            f"<style:text-properties {properties}/></style:style>\n")


def cycle_fixtures():
    # The cycles P1 <-> P2 and T1 <-> T2 come from Euro-Office/core#463. The chain Chain1 -> Chain2
    # -> Chain3 has no cycle: breaking the cycles must leave it whole.
    odt("style-parent-cycle-paragraph.odt",
        '  <text:p text:style-name="P1">Loop start</text:p>\n'
        '  <text:p text:style-name="P2">Loop end <text:span text:style-name="T1">in a span</text:span></text:p>\n'
        '  <text:p text:style-name="Chain1">Chain end</text:p>\n',
        odf_style("P1", "paragraph", "P2", 'fo:font-weight="bold"')
        + odf_style("P2", "paragraph", "P1", 'fo:font-style="italic"')
        # Before the text styles: x2t gives a span with a text style the text properties of the
        # last style of office:styles as well, which is not what this fixture is about.
        + odf_style("Chain1", "paragraph", "Chain2",
                    'style:text-underline-style="solid" style:text-underline-width="auto" style:text-underline-color="font-color"')
        + odf_style("Chain2", "paragraph", "Chain3", 'fo:font-style="italic"')
        + odf_style("Chain3", "paragraph", None, 'fo:color="#0000ff"')
        + odf_style("T1", "text", "T2", 'fo:font-weight="bold"')
        + odf_style("T2", "text", "T1", 'fo:font-style="italic"'),
        (2026, 1, 1, 0, 0, 0))


# Keep with next in a table


def keep_table_fixtures():
    # One paragraph style that keeps with the next paragraph, used outside a table and in a cell,
    # where one paragraph turns it off explicitly and one sets it without the style.
    cell = (w_p("Cell styled", '<w:pStyle w:val="KeepNext"/>')
            + w_p("Cell off", '<w:pStyle w:val="KeepNext"/>' + NEXT_OFF)
            + w_p("Cell direct", NEXT) + w_p("Cell plain"))
    table = ('<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid>'
             f'<w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{cell}</w:tc></w:tr>'
             f'<w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{w_p("Row 2")}</w:tc></w:tr></w:tbl>')
    docx("keep-in-table.docx",
         w_p("Start") + w_p("Outside styled", '<w:pStyle w:val="KeepNext"/>')
         + w_p("Outside off", '<w:pStyle w:val="KeepNext"/>' + NEXT_OFF) + table + w_p("End"),
         '<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>'
         + w_style("KeepNext", "Keep Next", NEXT))


# Tracked changes in legacy VML text boxes


REVISION = 'w:author="Test" w:date="2026-12-01T00:00:00Z"'


def revision_runs(prefix, first_id, case):
    """The runs PREFIX Left, Added, Removed and Right; Added inserted and Removed deleted as CASE says."""
    def run(word):
        return f"<w:r><w:t>{prefix}{word}</w:t></w:r>"
    added = run("Added")
    removed = run("Removed")
    if case in ("ins", "both"):
        added = f'<w:ins w:id="{first_id}" {REVISION}>{added}</w:ins>'
    if case == "both":
        removed = (f'<w:del w:id="{first_id + 1}" {REVISION}>'
                   f"<w:r><w:delText>{prefix}Removed</w:delText></w:r></w:del>")
    return run("Left") + added + removed + run("Right")


def vml_box(shape_id, runs):
    """A paragraph with a legacy VML text box (w:pict, no mc:AlternateContent) holding RUNS."""
    return ('<w:p><w:r><w:pict>'
            f'<v:shape id="{shape_id}" style="width:350pt;height:55pt" coordsize="21600,21600" '
            'path="m,l,21600r21600,l21600,xe" stroked="t">\n'
            f"        <v:textbox><w:txbxContent><w:p>{runs}</w:p></w:txbxContent></v:textbox>\n"
            "        </v:shape></w:pict></w:r></w:p>")


def vml_revision_fixtures():
    # Track changes on; a body paragraph and two VML text boxes, each with no revision (plain), an
    # insertion (ins) or an insertion and a deletion (both). The XML of the parts is the one the
    # issue was reproduced with in the app, without XML declarations.
    for case in ("plain", "ins", "both"):
        document = ('<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" '
                    'xmlns:v="urn:schemas-microsoft-com:vml"><w:body>'
                    f'<w:p>{revision_runs("Body", 1, case)}</w:p>'
                    + vml_box("_x0000_s1025", revision_runs("BoxA", 11, case))
                    + vml_box("_x0000_s1026", revision_runs("BoxB", 21, case))
                    + '<w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:body></w:document>')
        write_zip(f"vml-revisions-{case}.docx", [
            ("[Content_Types].xml", '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
             '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
             '<Default Extension="xml" ContentType="application/xml"/>'
             '<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
             '<Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>'
             "</Types>"),
            ("_rels/.rels", f'<Relationships xmlns="{REL_NS}"><Relationship Id="rId1" '
             f'Type="{OFFICE_REL}/officeDocument" Target="word/document.xml"/></Relationships>'),
            ("word/_rels/document.xml.rels", f'<Relationships xmlns="{REL_NS}"><Relationship Id="rId1" '
             f'Type="{OFFICE_REL}/settings" Target="settings.xml"/></Relationships>'),
            ("word/settings.xml", f'<w:settings xmlns:w="{W}"><w:trackRevisions/></w:settings>'),
            ("word/document.xml", document),
        ])


# Currency formats with brackets


# (format code, what it is about), for repro_currency_brackets.py, which writes the files itself:
# each in a file of its own, so that a format that stops x2t does not hide the others, and all
# in one. A row has the value in A and the format code as text in B.
CURRENCY_FORMATS = [
    ("[$€-407]#,##0.00", "token alone"),
    ("#,##0.00\\ [$€-407]", "token after the number"),
    ('[$€-407]#,##0.00" ]0,100["', "quoted ] and [ after the token"),
    ('[$€-407]#,##0.00" ["', "quoted [ after the token"),
    ("[$€-407]#,##0.00\\[", "escaped [ after the token"),
    ('[$€-407]#,##0.00"[x]"', "quoted [x] after the token"),
    ('"[x]"[$€-407]#,##0.00', "quoted [x] before the token"),
    ("\\[[$€-407]#,##0.00", "escaped [ before the token"),
    ("[$€-407]#,##0.00\\]", "escaped ] after the token"),
    ('#,##0.00" ["\\ [$€-407]', "quoted [ between the number and the token"),
]


def currency_value(row):
    """The value of ROW (0-based): another one in each row, so that rows cannot pass for each other."""
    return 1234.5 + 1000 * row


def currency_xlsx(path, formats):
    """An XLSX at PATH with a row for each of FORMATS, (format code, what it is about)."""
    from xml.sax.saxutils import escape, quoteattr
    s_ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
    num_fmts = "".join(f"<numFmt numFmtId=\"{164 + i}\" formatCode={quoteattr(code)}/>"
                       for i, (code, _) in enumerate(formats))
    xfs = '<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>' + "".join(
        f'<xf numFmtId="{164 + i}" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>'
        for i in range(len(formats)))
    rows = "".join(
        f'<row r="{i + 1}"><c r="A{i + 1}" s="{i + 1}"><v>{currency_value(i)}</v></c>'
        f'<c r="B{i + 1}" t="inlineStr"><is><t>{escape(code)}</t></is></c></row>'
        for i, (code, _) in enumerate(formats))
    write_zip(path, [
        ("[Content_Types].xml", XML + '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
         '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
         '<Default Extension="xml" ContentType="application/xml"/>'
         '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
         '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>'
         '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>'
         "</Types>"),
        ("_rels/.rels", XML + f'<Relationships xmlns="{REL_NS}"><Relationship Id="rId1" '
         f'Type="{OFFICE_REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>'),
        ("xl/workbook.xml", XML + f'<workbook xmlns="{s_ns}" xmlns:r="{OFFICE_REL}"><sheets>'
         '<sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>'),
        ("xl/_rels/workbook.xml.rels", XML + f'<Relationships xmlns="{REL_NS}">'
         f'<Relationship Id="rId1" Type="{OFFICE_REL}/worksheet" Target="worksheets/sheet1.xml"/>'
         f'<Relationship Id="rId2" Type="{OFFICE_REL}/styles" Target="styles.xml"/></Relationships>'),
        ("xl/styles.xml", XML + f'<styleSheet xmlns="{s_ns}"><numFmts count="{len(formats)}">{num_fmts}</numFmts>'
         '<fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>'
         '<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>'
         '<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>'
         '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>'
         f'<cellXfs count="{len(formats) + 1}">{xfs}</cellXfs>'
         '<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>'),
        ("xl/worksheets/sheet1.xml", XML + f'<worksheet xmlns="{s_ns}"><sheetData>{rows}</sheetData></worksheet>'),
    ])


GROUPS = {
    "keep": keep_fixtures,
    "notes": notes_fixtures,
    "cycle": cycle_fixtures,
    "keep-table": keep_table_fixtures,
    "vml": vml_revision_fixtures,
}


def main():
    names = sys.argv[1:] or list(GROUPS)
    for name in names:
        GROUPS[name]()


if __name__ == "__main__":
    main()
