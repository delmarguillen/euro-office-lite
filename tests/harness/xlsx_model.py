#!/usr/bin/env python3
"""xlsx_model.py FILE: what openpyxl reads in the spreadsheet FILE, one
key=value per line, for the xlsx-model check. A second reader of the saved
file: it does not depend on the order x2t writes attributes in.

Every cell that has a value or a style, every column with a width and every
cell style of the workbook. Cells of the first sheet are named by their
reference (A1); those of other sheets by sheet and reference (Data!A1).

  A1.value=1234.5              the stored value; a date as ISO 8601
  A1.type=n                    n number, s string, d date, b bool, f formula, e error
  A1.style=Totals              the cell style
  A1.font=Arial 14 bold        family, size, bold, italic, underline
  A1.font.color=FF9C0006       ARGB, theme:N[+TINT] or none; an indexed colour
                               as the ARGB of the palette of the workbook
  A1.format=#,##0.00
  A1.fill=FFFFEB9C             the colour of a solid fill, PATTERN COLOUR, or none
  A1.border.top=medium FF9C0006   left, top, right, bottom: style and colour, or none
  A1.align=center top wrap     horizontal, vertical, wrap; or none
  col.B.width=12.5
  style.Totals.builtin=none    the builtinId of the style, or none
  style.Totals.font=...        and .font.color, .format, .fill, .border.SIDE, .align
Exit status: 0, 2 the file could not be read.
"""
import sys
import zipfile

SIDES = ("left", "top", "right", "bottom")
# The palette indexed colours name: the workbook's own, or the default one.
# x2t writes a colour of the default palette as its index.
PALETTE = []


def number(value):
    """14.0 as 14, 12.5 as 12.5."""
    if value is None:
        return "none"
    return ("%f" % float(value)).rstrip("0").rstrip(".")


def colour(color):
    if color is None:
        return "none"
    if color.type == "rgb":
        return str(color.rgb)
    if color.type == "theme":
        tint = "" if not color.tint else "%+g" % color.tint
        return "theme:%d%s" % (color.theme, tint)
    if color.type == "indexed":
        return indexed(color.indexed)
    return "none"


def indexed(index):
    if index >= len(PALETTE):
        return "indexed:%d" % index
    return "FF" + PALETTE[index][-6:].upper()


def set_palette(workbook):
    from openpyxl.styles.colors import COLOR_INDEX
    PALETTE[:] = list(workbook._colors or COLOR_INDEX)


def font_of(font):
    parts = [str(font.name), number(font.sz)]
    if font.b:
        parts.append("bold")
    if font.i:
        parts.append("italic")
    if font.u:
        parts.append("underline")
    return " ".join(parts)


def fill_of(fill):
    pattern = getattr(fill, "patternType", None)
    if not pattern:
        return "none"
    if pattern == "solid":
        return colour(fill.fgColor)
    return "%s %s" % (pattern, colour(fill.fgColor))


def side_of(side):
    if side is None or not side.style:
        return "none"
    return "%s %s" % (side.style, colour(side.color))


def align_of(alignment):
    parts = [alignment.horizontal, alignment.vertical, "wrap" if alignment.wrap_text else None]
    parts = [part for part in parts if part]
    return " ".join(parts) or "none"


def value_of(cell):
    value = cell.value
    if hasattr(value, "isoformat"):
        return value.isoformat()
    return str(value)


def look_lines(name, font, fill, border, number_format, alignment):
    """The lines a cell and a cell style share."""
    lines = [
        "%s.font=%s" % (name, font_of(font)),
        "%s.font.color=%s" % (name, colour(font.color)),
        "%s.format=%s" % (name, number_format),
        "%s.fill=%s" % (name, fill_of(fill)),
    ]
    lines += ["%s.border.%s=%s" % (name, side, side_of(getattr(border, side))) for side in SIDES]
    lines.append("%s.align=%s" % (name, align_of(alignment)))
    return lines


def has_content(cell):
    return cell.value is not None or cell.has_style


def cell_lines(prefix, cell):
    name = prefix + cell.coordinate
    lines = [
        "%s.value=%s" % (name, value_of(cell)),
        "%s.type=%s" % (name, cell.data_type),
        "%s.style=%s" % (name, cell.style),
    ]
    return lines + look_lines(name, cell.font, cell.fill, cell.border, cell.number_format, cell.alignment)


def sheet_lines(sheet, prefix):
    lines = []
    for row in sheet.iter_rows():
        for cell in row:
            if has_content(cell):
                lines += cell_lines(prefix, cell)
    for letter, dimension in sorted(sheet.column_dimensions.items()):
        if dimension.customWidth or dimension.width:
            lines.append("%scol.%s.width=%s" % (prefix, letter, number(dimension.width)))
    return lines


def style_lines(style):
    name = "style." + style.name
    builtin = "none" if style.builtinId is None else str(style.builtinId)
    lines = ["%s.builtin=%s" % (name, builtin)]
    return lines + look_lines(name, style.font, style.fill, style.border, style.number_format, style.alignment)


def model_lines(workbook):
    set_palette(workbook)
    lines = []
    for index, sheet in enumerate(workbook.worksheets):
        prefix = "" if index == 0 else sheet.title + "!"
        lines += sheet_lines(sheet, prefix)
    for style in workbook._named_styles:
        lines += style_lines(style)
    return lines


def main(argv):
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    try:
        import openpyxl
    except ImportError:
        print("xlsx_model.py needs openpyxl (validators/install.sh)", file=sys.stderr)
        return 2
    try:
        workbook = openpyxl.load_workbook(argv[1])
    except (OSError, zipfile.BadZipFile, KeyError, ValueError) as error:
        print("openpyxl cannot read %s: %s" % (argv[1], error), file=sys.stderr)
        return 2
    print("\n".join(model_lines(workbook)))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
