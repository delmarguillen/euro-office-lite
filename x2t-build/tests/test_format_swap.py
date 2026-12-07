#!/usr/bin/env python3
"""Mutation check of the round trip: two cells that swap their number formats must show.

Takes the round trip of numfmt.xlsx made with our x2t, and in the workbook its
ODF cycle ends with swaps the styles of the cell in euros and of the cell in
dollars (the s attribute of the two cells in the sheet XML, nothing else). Then
it runs check_fixes.py on the original and on the swapped round trip.

Passes when the formats counted per workbook stay the same (all that was
compared before, so the swap went unseen) and the table of check_fixes.py
changes, in the row of the formats by cell. verify.sh then fails, because its
roundtrip.md is no longer expected.md.

Usage: test_format_swap.py RT_OFFICIAL RT_OWN WORK_DIR
Needs openpyxl and lxml. Exit code 1 when the swap goes unseen.
"""
import os
import shutil
import subprocess
import sys
import zipfile

import openpyxl
from lxml import etree

HERE = os.path.dirname(os.path.abspath(__file__))
CHECK_FIXES = os.path.join(HERE, "..", "check_fixes.py")
sys.path.insert(0, os.path.join(HERE, "..", "..", "tools", "odf-fidelity"))
from features import NS, features  # noqa: E402

NAME = "numfmt.xlsx"
FINAL = os.path.join("odf", "o2", "final.xlsx")
SHEET = "xl/worksheets/sheet1.xml"


def first_cell(path, mark):
    """The first cell of the first sheet whose number format holds mark, with its format."""
    sheet = openpyxl.load_workbook(path).worksheets[0]
    for row in sheet.iter_rows():
        for cell in row:
            if mark in cell.number_format:
                return cell.coordinate, cell.number_format
    sys.exit(f"ERROR: no cell of {path} has a number format with {mark}")


def swap_styles(sheet_xml, first, second):
    """The sheet XML with the s attributes of two cells swapped."""
    root = etree.fromstring(sheet_xml)
    a = root.find(f".//s:c[@r='{first}']", NS)
    b = root.find(f".//s:c[@r='{second}']", NS)
    style_a, style_b = a.get("s"), b.get("s")
    if style_a == style_b:
        sys.exit(f"ERROR: {first} and {second} have the same style {style_a}")
    a.set("s", style_b)
    b.set("s", style_a)
    return etree.tostring(root, xml_declaration=True, encoding="UTF-8", standalone=True)


def write_swapped(src, dst, first, second):
    """A copy of the workbook src in which two cells swap their styles; every other entry keeps its bytes."""
    with zipfile.ZipFile(src) as zin, zipfile.ZipFile(dst, "w", zipfile.ZIP_DEFLATED) as zout:
        for info in zin.infolist():
            data = zin.read(info.filename)
            if info.filename == SHEET:
                data = swap_styles(data, first, second)
            zout.writestr(info, data)


def table(rt_official, rt_own):
    run = subprocess.run([sys.executable, CHECK_FIXES, f"official={rt_official}", f"own={rt_own}", "--", NAME],
                         capture_output=True, text=True, check=True)
    return run.stdout.splitlines()


def main():
    rt_official, rt_own, work = sys.argv[1:4]
    swapped_rt = os.path.join(work, "rt-own-swapped")
    shutil.rmtree(swapped_rt, ignore_errors=True)
    shutil.copytree(os.path.join(rt_own, NAME), os.path.join(swapped_rt, NAME))

    final = os.path.join(rt_own, NAME, FINAL)
    euro, euro_format = first_cell(final, "€")
    dollar, dollar_format = first_cell(final, "[$$")
    print(f"Swapped: {euro} ({euro_format}) and {dollar} ({dollar_format}), in the ODF cycle of {NAME}")
    write_swapped(final, os.path.join(swapped_rt, NAME, FINAL), euro, dollar)

    before = features(final)
    after = features(os.path.join(swapped_rt, NAME, FINAL))
    counts_same = before["_number formats"] == after["_number formats"]
    cells_differ = before.get("_number formats by cell") != after.get("_number formats by cell")
    print(f"Formats counted per workbook: {'the same' if counts_same else 'different'}")
    print(f"Formats by cell: {'different' if cells_differ else 'the same'}")

    original = table(rt_official, rt_own)
    mutated = table(rt_official, swapped_rt)
    changed = [line for line in mutated if line not in original]
    print("Rows of check_fixes.py that change:")
    for line in changed:
        print("  " + line)

    if not counts_same:
        sys.exit("ERROR: the swap changed the formats counted per workbook; it is not a swap of two cells")
    if not cells_differ or not any(line.startswith("| number formats by cell") for line in changed):
        sys.exit("ERROR: the swap of two number formats goes unseen")
    print("OK: the swap of two currency formats changes the round trip table")


if __name__ == "__main__":
    main()
