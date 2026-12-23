#!/usr/bin/env python3
"""ODS gaps must not drop or move values on import or on the next save.

Usage: test_ods_row_gaps.py X2T_DIR [WORK_DIR]
"""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
import zipfile

MIME = "application/vnd.oasis.opendocument.spreadsheet"
NS = "urn:oasis:names:tc:opendocument:xmlns:"
TABLE = "{" + NS + "table:1.0}"
OFFICE = "{" + NS + "office:1.0}"
SHEET = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
LAST_ROW = 1048576


def convert(exe, src, dst):
    task = ET.Element("TaskQueueDataConvert")
    ET.SubElement(task, "m_sFileFrom").text = str(src)
    ET.SubElement(task, "m_sFileTo").text = str(dst)
    ET.SubElement(task, "m_nFormatTo").text = {".xlsx": "257", ".ods": "259"}[dst.suffix]
    ET.SubElement(task, "m_sTempDir").text = str(dst.parent)
    params = dst.with_suffix(".params.xml")
    ET.ElementTree(task).write(params, encoding="UTF-8", xml_declaration=True)
    if dst.exists():
        dst.unlink()
    subprocess.run([str(exe), str(params)], cwd=exe.parent, timeout=120, check=True,
                   env=dict(os.environ, LD_LIBRARY_PATH=str(exe.parent)))


def row(cells, count=1):
    repeat = f' table:number-rows-repeated="{count}"' if count > 1 else ""
    return f'<table:table-row table:style-name="ro1"{repeat}>{cells}</table:table-row>'


def text_cell(value):
    return f'<table:table-cell office:value-type="string"><text:p>{value}</text:p></table:table-cell>'


def fixture(path, gaps, columns, edge):
    blank = f'<table:table-cell table:number-columns-repeated="{columns}"/>'
    rows = row(text_cell("top") + '<table:table-cell/>')
    for gap in gaps:
        rows += row(blank, gap)
    if edge:
        rows += row(text_cell("edge"), 2)
    else:
        rows += row('<table:table-cell/>' + text_cell("after"))
        rows += row('<table:table-cell table:style-name="ce1" table:number-columns-repeated="2"/>', 3)
        rows += row('<table:table-cell office:value-type="float" office:value="7"><text:p>7</text:p></table:table-cell>')
        rows += row(text_cell("x"), 2)
    write_ods(path, columns, rows)


def write_ods(path, columns, rows):
    xml = f"""<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="{NS}office:1.0" xmlns:table="{NS}table:1.0"
 xmlns:style="{NS}style:1.0" xmlns:text="{NS}text:1.0" xmlns:fo="{NS}xsl-fo-compatible:1.0" office:version="1.3">
<office:automatic-styles>
<style:style style:name="ro1" style:family="table-row">
<style:table-row-properties style:row-height="0.452cm" style:use-optimal-row-height="true"/>
</style:style>
<style:style style:name="ce1" style:family="table-cell">
<style:table-cell-properties fo:background-color="#ffff00"/>
</style:style>
</office:automatic-styles>
<office:body><office:spreadsheet><table:table table:name="Gap">
<table:table-column table:number-columns-repeated="{columns}"/>
{rows}
</table:table></office:spreadsheet></office:body></office:document-content>"""
    manifest = f"""<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="{NS}manifest:1.0" manifest:version="1.3">
<manifest:file-entry manifest:full-path="/" manifest:media-type="{MIME}"/>
<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>
</manifest:manifest>"""
    with zipfile.ZipFile(path, "w") as out:
        out.writestr("mimetype", MIME)
        out.writestr("content.xml", xml)
        out.writestr("META-INF/manifest.xml", manifest)


def xlsx_values(path):
    with zipfile.ZipFile(path) as z:
        strings = []
        if "xl/sharedStrings.xml" in z.namelist():
            root = ET.fromstring(z.read("xl/sharedStrings.xml"))
            strings = ["".join(s.itertext()) for s in root.findall(SHEET + "si")]
        with z.open("xl/worksheets/sheet1.xml") as sheet:
            return sheet_values(sheet, strings)


def sheet_values(sheet, strings):
    # The wide case can expand to a million empty cells on the return trip.
    values = []
    for _, r in ET.iterparse(sheet):
        if r.tag != SHEET + "row":
            continue
        number = int(r.attrib["r"])
        if not 1 <= number <= LAST_ROW:
            raise ValueError(f"invalid row {number}")
        for c in r.findall(SHEET + "c"):
            ref = c.attrib["r"]
            if ref.lstrip("ABCDEFGHIJKLMNOPQRSTUVWXYZ") != str(number):
                raise ValueError(f"{ref} on row {number}")
            value = c.findtext(SHEET + "v")
            if c.get("t") == "inlineStr":
                value = "".join(c.find(SHEET + "is").itertext())
            elif not value:
                continue
            elif c.get("t") == "s":
                value = strings[int(value)]
            elif c.get("t") == "b":
                value = value == "1"
            elif c.get("t", "n") == "n":
                value = float(value)
            values.append((ref, value))
        r.clear()
    return values


def column_name(number):
    result = ""
    while number:
        number, letter = divmod(number - 1, 26)
        result = chr(65 + letter) + result
    return result


def ods_values(path):
    with zipfile.ZipFile(path) as z:
        root = ET.fromstring(z.read("content.xml"))
    values = []
    number = 1
    for r in root.iter(TABLE + "table-row"):
        rows = int(r.get(TABLE + "number-rows-repeated", 1))
        cells = []
        col = 0
        for c in r.findall(TABLE + "table-cell"):
            width = int(c.get(TABLE + "number-columns-repeated", 1))
            value = "".join(c.itertext()).strip()
            kind = c.get(OFFICE + "value-type")
            if kind == "float":
                value = float(c.attrib[OFFICE + "value"])
            elif kind == "boolean":
                value = c.attrib[OFFICE + "boolean-value"] in ("true", "1")
            elif kind == "string":
                value = c.get(OFFICE + "string-value", value)
            if value != "":
                if width != 1 or rows > 1001:
                    raise ValueError(f"unexpected repetition on row {number}")
                cells.append((column_name(col + 1), value))
            col += width
        if cells:
            for i in range(rows):
                values.extend((letter + str(number + i), value) for letter, value in cells)
        number += rows
    return values


def extra_cases():
    wide = '<table:table-cell table:number-columns-repeated="1024"/>' + text_cell("right")
    rows = row(text_cell("top")) + row(wide, 1001) + row(text_cell("end"))
    expected = [("A1", "top")] + [("AMK" + str(i), "right") for i in range(2, 1003)]
    yield "wide", 1025, rows, expected + [("A1003", "end")]

    # No text:p. Adjacent single-cell rows have the same default style.
    rows = row(text_cell("top")) + row("<table:table-cell/>")
    rows += row('<table:table-cell office:value-type="float" office:value="0"/>', 2)
    rows += row('<table:table-cell office:value-type="boolean" office:boolean-value="false"/>', 2)
    rows += row('<table:table-cell office:value-type="string" office:string-value="kept"/>', 2)
    yield "typed", 1, rows, [("A1", "top"), ("A3", 0.0), ("A4", 0.0), ("A5", False),
                             ("A6", False), ("A7", "kept"), ("A8", "kept")]


def main():
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    directory = Path(sys.argv[1]).resolve()
    exe = directory / ("x2t.exe" if os.name == "nt" else "x2t")
    if not exe.exists():
        exe = directory / "x2t-x86_64-unknown-linux-gnu"
    work = Path(sys.argv[2] if len(sys.argv) == 3 else tempfile.mkdtemp()).resolve()
    failed = 0
    cases = []
    for name, gaps, columns, first in [
        ("long", [4999], 2, 5001),
        ("short", [3839], 2, 3841),
        ("split", [1, 3838], 1024, 3841),
        ("edge", [LAST_ROW - 2], 2, LAST_ROW),
    ]:
        src = work / name / "sample.ods"
        src.parent.mkdir(parents=True, exist_ok=True)
        edge = name == "edge"
        fixture(src, gaps, columns, edge)
        expected = [("A1", "top")]
        if edge:
            expected.append((f"A{LAST_ROW}", "edge"))
        else:
            expected.extend([(f"B{first}", "after"), (f"A{first+4}", 7.0),
                             (f"A{first+5}", "x"), (f"A{first+6}", "x")])
        cases.append((name, src, expected))
    for name, columns, rows, expected in extra_cases():
        src = work / name / "sample.ods"
        src.parent.mkdir(parents=True, exist_ok=True)
        write_ods(src, columns, rows)
        cases.append((name, src, expected))
    for name, src, expected in cases:
        folder = src.parent
        steps = ["import.xlsx"] if name == "edge" else ["import.xlsx", "saved.ods", "reopened.xlsx"]
        for step in steps:
            dst = folder / step
            convert(exe, src, dst)
            found = ods_values(dst) if dst.suffix == ".ods" else xlsx_values(dst)
            # Python compares False equal to numeric zero.
            if found != expected or [type(v) for _, v in found] != [type(v) for _, v in expected]:
                failed += 1
                print(f"{name} {step}: FAIL expected {len(expected)} {expected[:10]}, "
                      f"found {len(found)} {found[:10]}")
            else:
                print(f"{name} {step}: ok {len(found)} values")
            src = dst
    return int(failed != 0)


if __name__ == "__main__":
    sys.exit(main())
