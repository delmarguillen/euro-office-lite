# A six-column table with row totals and three external structured references.
from pathlib import Path
import runpy
import sys
import zipfile

base = runpy.run_path(str(Path(__file__).with_name("mkxlsx.py")))
main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
names = ["Item", "Prio - North", "Points - North", "Prio - South", "Points - South", "Total"]


def make_row(i, cells):
    return f'<row r="{i}">' + "".join(cells) + "</row>"


def inline(address, value):
    return f'<c r="{address}" t="inlineStr"><is><t>{value}</t></is></c>'


def formula(address, expression, value):
    return f'<c r="{address}"><f>{expression}</f><v>{value}</v></c>'


rows = [make_row(1, [inline(col+"1", name) for col, name in zip("ABCDEF", names)])]
total = "Items[[#This Row],[Points - North]]+Items[[#This Row],[Points - South]]"
for i, (north, south) in enumerate([(10, 5), (20, 6), (30, 7)], 2):
    cells = [inline(f"A{i}", f"item{i}")]
    for col, value in zip("BCDE", [1, north, 2, south]):
        cells.append(f'<c r="{col}{i}"><v>{value}</v></c>')
    cells.append(formula(f"F{i}", total, north+south))
    rows.append(make_row(i, cells))
for i, (name, value) in enumerate(zip([names[2], names[4], names[5]], [60, 18, 78]), 7):
    rows.append(make_row(i, [formula(f"A{i}", f"SUM(Items[{name}])", value)]))

sheet = f"""<worksheet xmlns="{main}" xmlns:r="{rel}">
<sheetData>{''.join(rows)}</sheetData>
<tableParts count="1"><tablePart r:id="rId1"/></tableParts></worksheet>"""
links = f"""<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="{rel}/table" Target="../tables/table1.xml"/></Relationships>"""
columns = "".join(f'<tableColumn id="{i}" name="{name}"/>' for i, name in enumerate(names, 1))
table = f"""<table xmlns="{main}" id="1" name="Items" displayName="Items" ref="A1:F4" totalsRowShown="0">
<autoFilter ref="A1:F4"/><tableColumns count="6">{columns}</tableColumns>
<tableStyleInfo name="TableStyleLight9" showRowStripes="1"/></table>"""
types = base["CONTENT_TYPES"].replace("</Types>",
    '<Override PartName="/xl/tables/table1.xml" '
    'ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml"/></Types>')
add = base["add"]
with zipfile.ZipFile(sys.argv[1], "w") as output:
    add(output, "[Content_Types].xml", types)
    add(output, "_rels/.rels", base["RELS"])
    add(output, "xl/workbook.xml", base["WORKBOOK"])
    add(output, "xl/_rels/workbook.xml.rels", base["WORKBOOK_RELS"])
    add(output, "xl/styles.xml", base["STYLES"])
    add(output, "xl/worksheets/sheet1.xml", sheet)
    add(output, "xl/worksheets/_rels/sheet1.xml.rels", links)
    add(output, "xl/tables/table1.xml", table)
