#!/usr/bin/env python3
"""DOCX -> ODT: a header drawing looks the same in every section that uses the header.

The header and footer of a section are converted where the section starts. When
it starts with a table, x2t 10.0.0.169 takes that table of the body for a table
around the drawings of the header: a line is anchored "to character" instead of
"to paragraph", and an object shape goes behind the text. Patch 0013 fixes it.

The fixture is the one of the fix (Euro-Office/core 5932875ce): header A has its
drawings in plain paragraphs, header B in a table of the header, and each is
used by a section that starts with a paragraph and by one that starts with a table.
The checks are the three of the test that comes with the fix:
  - header A: the same drawings in all its master pages, not cell drawings;
  - header B: its drawings stay cell drawings;
  - the drawing in the table of the body stays a cell drawing.

Usage: test_header_drawing.py X2T_DIR [WORK_DIR]
Needs lxml. Exit code 1 when a check fails.
"""
import os
import subprocess
import sys
import tempfile
import zipfile
from xml.sax.saxutils import escape

from lxml import etree

FIXTURE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fixtures",
                       "header_drawing_section_starts_with_table.docx")
STYLE = "urn:oasis:names:tc:opendocument:xmlns:style:1.0"
TEXT = "urn:oasis:names:tc:opendocument:xmlns:text:1.0"
DRAW = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
TABLE = "urn:oasis:names:tc:opendocument:xmlns:table:1.0"
ODT_FORMAT = 67


def convert(x2t_dir, src, dst):
    params = dst + ".params.xml"
    with open(params, "w") as f:
        f.write('<?xml version="1.0" encoding="utf-8"?>\n'
                '<TaskQueueDataConvert xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" '
                'xmlns:xsd="http://www.w3.org/2001/XMLSchema">\n'
                f"<m_sFileFrom>{escape(src)}</m_sFileFrom>\n<m_sFileTo>{escape(dst)}</m_sFileTo>\n"
                f"<m_nFormatTo>{ODT_FORMAT}</m_nFormatTo>\n"
                f"<m_sTempDir>{escape(os.path.dirname(dst))}</m_sTempDir>\n</TaskQueueDataConvert>")
    exe = os.path.join(x2t_dir, "x2t-x86_64-unknown-linux-gnu")
    if not os.path.exists(exe):
        exe = os.path.join(x2t_dir, "x2t")
    done = subprocess.run([exe, params], cwd=x2t_dir, env=dict(os.environ, LD_LIBRARY_PATH=x2t_dir),
                          capture_output=True, text=True, timeout=300)
    os.remove(params)
    if done.returncode != 0:
        raise SystemExit(f"x2t {src} -> {dst}: exit {done.returncode} {done.stderr}{done.stdout}")


def graphic_properties(root, drawing):
    """The attributes of the graphic properties of the style of a drawing, as sorted text."""
    name = drawing.get("{%s}style-name" % DRAW)
    for style in root.iter("{%s}style" % STYLE):
        if style.get("{%s}name" % STYLE) == name and style.get("{%s}family" % STYLE) == "graphic":
            props = style.find("{%s}graphic-properties" % STYLE)
            if props is None:
                return {}
            return {etree.QName(key).localname: value for key, value in sorted(props.attrib.items())}
    return {}


def describe(root, drawing):
    """Anchor, vertical-rel and run-through of a drawing, or None when it is missing."""
    if drawing is None:
        return None
    props = graphic_properties(root, drawing)
    return (drawing.get("{%s}anchor-type" % TEXT), props.get("vertical-rel", ""), props.get("run-through", ""),
            tuple(props.items()))


def header_pages(styles, content, marker):
    """One entry per master page whose header holds the marker: where it starts, its line, its shape."""
    table_masters = {style.get("{%s}master-page-name" % STYLE) for style in content.iter("{%s}style" % STYLE)
                     if style.get("{%s}family" % STYLE) == "table"}
    pages = []
    for master in styles.iter("{%s}master-page" % STYLE):
        if marker not in "".join(master.itertext()):
            continue
        name = master.get("{%s}name" % STYLE)
        pages.append(("table" if name in table_masters else "paragraph",
                      describe(styles, master.find(".//{%s}line" % DRAW)),
                      describe(styles, master.find(".//{%s}rect" % DRAW))))
    return pages


def check_header(pages, line, shape):
    """Returns "" when every page has the expected (anchor, vertical-rel) line and (anchor, run-through) shape."""
    starts = {page[0] for page in pages}
    if starts != {"table", "paragraph"}:
        return f"master pages start at {sorted(starts)}, expected one at a table and one at a paragraph"
    for start, page_line, page_shape in pages:
        if page_line is None or page_shape is None:
            return f"section that starts with a {start}: a drawing is missing"
        if page_line[:2] != line:
            return f"section that starts with a {start}: line anchor={page_line[0]} vertical-rel={page_line[1]}"
        if (page_shape[0], page_shape[2]) != shape:
            return f"section that starts with a {start}: shape anchor={page_shape[0]} run-through={page_shape[2] or '-'}"
        if (page_line, page_shape) != pages[0][1:]:
            return f"section that starts with a {start}: other graphic properties than the first master page"
    return ""


def check_body(content):
    cell = content.find(".//{%s}table-cell" % TABLE)
    line = cell.find(".//{%s}line" % DRAW) if cell is not None else None
    found = describe(content, line)
    if found is None or line.get("{%s}name" % DRAW) != "Rule 3":
        return "no line 'Rule 3' in the first cell of the body"
    if found[:2] != ("char", "paragraph-content"):
        return f"line anchor={found[0]} vertical-rel={found[1]}"
    return ""


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="header-drawing-")
    os.makedirs(work, exist_ok=True)
    odt = os.path.join(work, "header-drawing.odt")
    convert(x2t_dir, FIXTURE, odt)
    package = zipfile.ZipFile(odt)
    styles = etree.fromstring(package.read("styles.xml"))
    content = etree.fromstring(package.read("content.xml"))

    checks = [
        ("header A, drawings in plain paragraphs: line to paragraph, shape as character in front",
         check_header(header_pages(styles, content, "HEADER-A"), ("paragraph", "paragraph"), ("as-char", ""))),
        ("header B, drawings in a table of the header: cell drawings",
         check_header(header_pages(styles, content, "HEADER-B"), ("char", "paragraph-content"), ("as-char", "background"))),
        ("drawing in the table of the body: cell drawing", check_body(content)),
    ]
    failed = 0
    print("| check | result |")
    print("|---|---|")
    for name, wrong in checks:
        failed += bool(wrong)
        print(f"| {name} | {'FAIL: ' + wrong if wrong else 'ok'} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
