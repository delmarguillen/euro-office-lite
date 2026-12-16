"""Create a small spreadsheet template with the paste source below a table."""
from pathlib import Path
import sys
from zipfile import ZipFile, ZipInfo


def write_template(path, case):
    rel = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
    main = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'
    package = 'http://schemas.openxmlformats.org/package/2006'
    mime = 'application/vnd.openxmlformats-officedocument.spreadsheetml'

    def relationships(kind, dest):
        return (f'<Relationships xmlns="{package}/relationships">'
                f'<Relationship Id="rId1" Type="{rel}/{kind}" Target="{dest}"/>'
                '</Relationships>')

    def text(ref, value):
        return f'<c r="{ref}" t="inlineStr"><is><t>{value}</t></is></c>'

    cost = text('C6', 'Cost')
    if case == 'calculated':
        cost = '<c r="C6" t="str"><f>"Cost"</f><v>Cost</v></c>'
    rows = [
        '<row r="1">' + text('A1', 'OldA') + text('B1', 'OldB') + text('C1', 'OldC') + '</row>',
        '<row r="2"><c r="A2"><v>1</v></c><c r="B2"><v>2</v></c><c r="C2"><v>7</v></c></row>',
        '<row r="6">' + text('A6', 'City') + text('B6', 'Item') + cost + '</row>',
    ]
    if case == 'mixed':
        rows.append('<row r="7"><c r="A7"><v>4</v></c><c r="B7"><v>3</v></c>'
                    '<c r="C7"><f>B7+2</f><v>5</v></c></row>')

    parts = {
        '[Content_Types].xml': f'''<Types xmlns="{package}/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="{mime}.template.main+xml"/>
<Override PartName="/xl/worksheets/sheet1.xml" ContentType="{mime}.worksheet+xml"/>
<Override PartName="/xl/styles.xml" ContentType="{mime}.styles+xml"/>
<Override PartName="/xl/tables/table1.xml" ContentType="{mime}.table+xml"/>
</Types>''',
        '_rels/.rels': relationships('officeDocument', 'xl/workbook.xml'),
        'xl/workbook.xml': f'''<workbook xmlns="{main}" xmlns:r="{rel}">
<sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>''',
        'xl/_rels/workbook.xml.rels': f'''<Relationships xmlns="{package}/relationships">
<Relationship Id="rId1" Type="{rel}/worksheet" Target="worksheets/sheet1.xml"/>
<Relationship Id="rId2" Type="{rel}/styles" Target="styles.xml"/></Relationships>''',
        'xl/styles.xml': f'''<styleSheet xmlns="{main}">
<fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>
<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
<cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs>
<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>
</styleSheet>''',
        'xl/worksheets/_rels/sheet1.xml.rels': relationships('table', '../tables/table1.xml'),
        'xl/worksheets/sheet1.xml': f'''<worksheet xmlns="{main}" xmlns:r="{rel}">
<cols><col min="1" max="3" width="18" customWidth="1"/></cols>
<sheetData>{''.join(rows)}</sheetData>
<tableParts count="1"><tablePart r:id="rId1"/></tableParts></worksheet>''',
        'xl/tables/table1.xml': f'''<table xmlns="{main}" id="1" name="Table1" displayName="Table1" ref="A1:C2" totalsRowShown="0">
<autoFilter ref="A1:C2"/><tableColumns count="3">
<tableColumn id="1" name="OldA"/><tableColumn id="2" name="OldB"/><tableColumn id="3" name="OldC"/>
</tableColumns><tableStyleInfo name="TableStyleMedium2" showRowStripes="1"/></table>''',
    }
    with ZipFile(path, 'w') as book:
        for name, xml in parts.items():
            book.writestr(ZipInfo(name), xml)


if __name__ == '__main__':
    write_template(Path(sys.argv[1]), sys.argv[2])
