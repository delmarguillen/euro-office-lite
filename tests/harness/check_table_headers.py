"""Check the physical first row, not the copy source further down the sheet."""
from pathlib import Path
import subprocess
import sys
from xml.etree import ElementTree
from zipfile import ZipFile


def read_book(path):
    with ZipFile(path) as book:
        def part(name):
            return ElementTree.fromstring(book.read('xl/' + name + '.xml'))

        table = part('tables/table1')
        columns = [col.get('name') for col in table.findall('.//{*}tableColumn')]
        texts = [''.join(row.itertext()) for row in part('sharedStrings').findall('{*}si')]
        sheet = part('worksheets/sheet1')
        cells = {cell.get('r'): cell for cell in sheet.findall('.//{*}c')}

        def value(ref):
            cell = cells[ref]
            raw = cell.findtext('{*}v')
            return texts[int(raw)] if cell.get('t') == 's' else raw

        first = [value(ref) for ref in ('A1', 'B1', 'C1')]
        formula = cells['C2'].findtext('{*}f')
        return columns, first, formula, value('C2')


def pdf_header(path):
    text = subprocess.check_output(['pdftotext', '-layout', str(path), '-'], text=True)
    return next((line.split() for line in text.splitlines() if line.strip()), [])


def check(folder, case):
    columns, first, formula, result = read_book(folder / 'saved.xlsx')
    pdf = pdf_header(folder / 'saved.pdf')
    reopened = pdf_header(folder / 'reopened.pdf')
    print(f'cells={first}, names={columns}, C2={formula}/{result}, PDF={pdf}, reopened PDF={reopened}')
    expected = ['City', 'Item', 'Cost']
    if first != expected:
        return 1
    if case == 'mixed' and (formula != 'B2+2' or result != '5'):
        return 1
    if case != 'mixed' and (formula or result != '7'):
        return 1
    if columns == pdf == reopened == expected:
        return 0
    if columns == pdf == reopened == ['City', 'OldB', 'OldC']:
        return 2
    return 1


if __name__ == '__main__':
    sys.exit(check(Path(sys.argv[1]), sys.argv[2]))
