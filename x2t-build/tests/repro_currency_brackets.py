#!/usr/bin/env python3
"""XLSX -> ODS -> XLSX: currency formats with brackets and quotes, for each x2t given.

Not a test: it shows what each x2t does, to compare them. To get the number
part of a currency format, x2t erases the code from a '[' to the last ']';
a literal '[' or ']' around the currency token ([$€-407]) can move those
positions.

For each format of make_fixtures.CURRENCY_FORMATS, alone in an XLSX of its
own (value 1234.5), and for all of them in one XLSX, each x2t goes the way of
the app: XLSX -> Editor.bin -> ODS -> Editor.bin -> XLSX. Shown for each
format: whether each step ends, the value of the cell in the ODS and in the
last XLSX, the data style of the cell in the ODS (its kind and its parts in
order: "text", the currency symbol, the number with its decimals, minimum
integer digits and grouping), the format code of the last XLSX, and the text
each of them gives for the value. That text is worked out here from the
format, the same way for both, with the separators of the code (',' and '.');
with LibreOffice installed (soffice), the text LibreOffice shows on opening
the ODS and the last XLSX is added.

Usage: repro_currency_brackets.py NAME=X2T_DIR [NAME=X2T_DIR ...] WORK_DIR
Needs lxml.
"""
import csv
import os
import re
import shutil
import subprocess
import sys
import zipfile
from decimal import ROUND_HALF_UP, Decimal
from xml.sax.saxutils import escape

from lxml import etree

import make_fixtures

S = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
OFFICE = "urn:oasis:names:tc:opendocument:xmlns:office:1.0"
STYLE = "urn:oasis:names:tc:opendocument:xmlns:style:1.0"
TABLE = "urn:oasis:names:tc:opendocument:xmlns:table:1.0"
NUMBER = "urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0"
FORMAT = {"bin": 8192, "xlsx": 257, "ods": 259}
STEPS = [("xlsx", "open/Editor.bin"), ("open/Editor.bin", "result.ods"), ("result.ods", "reopen/Editor.bin"),
         ("reopen/Editor.bin", "final.xlsx")]
# Built-in number formats of XLSX that a code can come back as.
BUILTIN = {0: "General", 2: "0.00", 4: "#,##0.00"}


def convert(x2t_dir, src, dst):
    """Converts SRC to DST; "" when x2t succeeds, else its exit code and the end of what it said."""
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    params = dst + ".params.xml"
    with open(params, "w") as f:
        f.write('<?xml version="1.0" encoding="utf-8"?>\n'
                '<TaskQueueDataConvert xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" '
                'xmlns:xsd="http://www.w3.org/2001/XMLSchema">\n'
                f"<m_sFileFrom>{escape(src)}</m_sFileFrom>\n<m_sFileTo>{escape(dst)}</m_sFileTo>\n"
                f"<m_nFormatTo>{FORMAT[dst.rsplit('.', 1)[1]]}</m_nFormatTo>\n"
                f"<m_sTempDir>{escape(os.path.dirname(dst))}</m_sTempDir>\n</TaskQueueDataConvert>")
    exe = os.path.join(x2t_dir, "x2t-x86_64-unknown-linux-gnu")
    if not os.path.exists(exe):
        exe = os.path.join(x2t_dir, "x2t")
    try:
        done = subprocess.run([exe, params], cwd=x2t_dir, env=dict(os.environ, LD_LIBRARY_PATH=x2t_dir),
                              capture_output=True, text=True, timeout=120)
    except subprocess.TimeoutExpired:
        return "timeout"
    finally:
        os.remove(params)
    if done.returncode != 0:
        said = (done.stderr + done.stdout).strip().splitlines()
        return f"exit {done.returncode}" + (f" ({said[-1][:60]})" if said else "")
    return ""


# Text of a value for a format


def group(digits, grouping):
    """DIGITS with a ',' between each three from the right when GROUPING; leading zeros stay."""
    if not grouping:
        return digits
    head = len(digits) % 3 or 3
    return ",".join([digits[:head]] + [digits[i:i + 3] for i in range(head, len(digits), 3)])


def number_text(value, decimals, min_integer, grouping):
    # Half up, as spreadsheets round, not to even as Python does.
    text = str(Decimal(repr(abs(value))).quantize(Decimal(1).scaleb(-decimals), rounding=ROUND_HALF_UP))
    whole, _, fraction = text.partition(".")
    whole = whole.lstrip("0").rjust(min_integer, "0") if min_integer else whole.lstrip("0")
    whole = group(whole, grouping) if whole else ""
    return ("-" if value < 0 else "") + whole + ("." + fraction if decimals else "")


def code_text(code, value):
    """The text of VALUE (not negative) under the first section of the XLSX format CODE."""
    i, out, number_done = 0, [], False
    while i < len(code):
        c = code[i]
        if c == ";":
            break
        if c == '"':
            end = code.find('"', i + 1)
            end = len(code) if end < 0 else end
            out.append(code[i + 1:end])
            i = end + 1
        elif c == "\\" and i + 1 < len(code):
            out.append(code[i + 1])
            i += 2
        elif c == "[":
            end = code.find("]", i)
            end = len(code) if end < 0 else end
            token = code[i + 1:end]
            if token.startswith("$"):
                out.append(token[1:].split("-")[0])
            i = end + 1
        elif c in "_*" and i + 1 < len(code):
            out.append(" " if c == "_" else "")
            i += 2
        elif c in "#0?" or (c in ",." and not number_done and re.match(r"[#0?,.]*[#0?]", code[i:])):
            match = re.match(r"[#0?,.]+", code[i:])
            pattern = match.group(0)
            if not number_done:
                integer, _, fraction = pattern.partition(".")
                out.append(number_text(value, sum(ch in "#0?" for ch in fraction), integer.count("0"),
                                       "," in integer.strip(",")))
                number_done = True
            i += len(pattern)
        else:
            out.append(c)
            i += 1
    return "".join(out)


# ODS


def ods_cells(ods):
    """{row: (value, data style description, text)} of the first column of ODS (rows from 1)."""
    package = zipfile.ZipFile(ods)
    content = etree.fromstring(package.read("content.xml"))
    styles = etree.fromstring(package.read("styles.xml"))
    cell_styles = {s.get("{%s}name" % STYLE): s for s in content.iter("{%s}style" % STYLE)}
    data_styles = {}
    for root in (styles, content):
        for element in root.iter():
            if isinstance(element.tag, str) and element.tag.startswith("{%s}" % NUMBER) and element.get("{%s}name" % STYLE):
                data_styles[element.get("{%s}name" % STYLE)] = element
    cells, row_number = {}, 0
    for row in content.iter("{%s}table-row" % TABLE):
        row_number += 1
        cell = row.find("{%s}table-cell" % TABLE)
        if cell is None or cell.get("{%s}value" % OFFICE) is None:
            continue
        value = float(cell.get("{%s}value" % OFFICE))
        cell_style = cell_styles.get(cell.get("{%s}style-name" % TABLE))
        data_style = data_styles.get(cell_style.get("{%s}data-style-name" % STYLE)) if cell_style is not None else None
        cells[row_number] = (cell.get("{%s}value" % OFFICE),) + describe(data_style, value)
    return cells


def describe(data_style, value):
    """(description of the ODF data style, text it gives for VALUE)."""
    if data_style is None:
        return "no data style", str(value)
    parts, text = [], []
    for child in data_style:
        if not isinstance(child.tag, str):
            continue
        tag = etree.QName(child).localname
        if tag == "text":
            parts.append(f'"{child.text or ""}"')
            text.append(child.text or "")
        elif tag == "currency-symbol":
            language = "-".join(filter(None, (child.get("{%s}language" % NUMBER), child.get("{%s}country" % NUMBER))))
            parts.append(f"symbol {child.text}" + (f" ({language})" if language else ""))
            text.append(child.text or "")
        elif tag == "number":
            decimals = int(child.get("{%s}decimal-places" % NUMBER, "0"))
            min_integer = int(child.get("{%s}min-integer-digits" % NUMBER, "0"))
            grouping = child.get("{%s}grouping" % NUMBER) == "true"
            parts.append(f"number {decimals} dec, {min_integer} int{', grouping' if grouping else ''}")
            text.append(number_text(value, decimals, min_integer, grouping))
        elif tag == "map":
            parts.append(f"map {child.get('{%s}condition' % STYLE)}")
        elif tag not in ("text-properties",):
            parts.append(tag)
    return f"{etree.QName(data_style).localname}: " + ", ".join(parts), "".join(text)


# XLSX


def xlsx_cells(xlsx):
    """{row: (value, format code, text)} of the first column of XLSX."""
    package = zipfile.ZipFile(xlsx)
    styles = etree.fromstring(package.read("xl/styles.xml"))
    codes = {int(f.get("numFmtId")): f.get("formatCode") for f in styles.iter("{%s}numFmt" % S)}
    xfs = styles.findall("{%s}cellXfs/{%s}xf" % (S, S))
    sheet = etree.fromstring(package.read("xl/worksheets/sheet1.xml"))
    cells = {}
    for cell in sheet.iter("{%s}c" % S):
        column, row = re.match(r"([A-Z]+)(\d+)", cell.get("r")).groups()
        value = cell.find("{%s}v" % S)
        if column != "A" or value is None:
            continue
        number_format = int(xfs[int(cell.get("s", "0"))].get("numFmtId", "0"))
        code = codes.get(number_format, BUILTIN.get(number_format, f"built-in {number_format}"))
        cells[int(row)] = (value.text, code, code_text(code, float(value.text)))
    return cells


# What LibreOffice shows


def libreoffice_texts(path, work):
    """{row: text} LibreOffice shows in column A of PATH, or {} without LibreOffice."""
    soffice = shutil.which("soffice")
    if not soffice:
        return {}
    out = os.path.join(work, "lo-" + os.path.basename(path).replace(".", "-"))
    os.makedirs(out, exist_ok=True)
    # 76: UTF-8; the last token true: save the cell contents as shown.
    subprocess.run([soffice, "--headless", f"-env:UserInstallation=file://{work}/lo-profile",
                    "--convert-to", 'csv:Text - txt - csv (StarCalc):44,34,76,1,,0,false,true,true', "--outdir", out, path],
                   capture_output=True, timeout=180)
    found = os.path.join(out, os.path.basename(path).rsplit(".", 1)[0] + ".csv")
    if not os.path.exists(found):
        return {}
    with open(found, encoding="utf-8") as f:
        return {i + 1: row[0] for i, row in enumerate(csv.reader(f)) if row}


def run(x2t_dir, src, work):
    """(step results, ODS cells, last XLSX cells, LibreOffice texts of the ODS and of the last XLSX)."""
    results, previous = [], src
    for _, dst in STEPS:
        target = os.path.join(work, dst)
        error = convert(x2t_dir, previous, target)
        results.append(error or "ok")
        if error:
            break
        previous = target
    ods = os.path.join(work, "result.ods")
    final = os.path.join(work, "final.xlsx")
    ods_found = ods_cells(ods) if results[1:2] == ["ok"] else {}
    final_found = xlsx_cells(final) if len(results) == 4 and results[3] == "ok" else {}
    lo_ods = libreoffice_texts(ods, work) if ods_found else {}
    lo_final = libreoffice_texts(final, work) if final_found else {}
    return results, ods_found, final_found, lo_ods, lo_final


def main():
    if len(sys.argv) < 3 or "=" not in sys.argv[1]:
        sys.exit(__doc__)
    work = os.path.abspath(sys.argv[-1])
    builds = [a.split("=", 1) for a in sys.argv[1:-1]]
    formats = make_fixtures.CURRENCY_FORMATS
    os.makedirs(work, exist_ok=True)
    sources = []
    for i, entry in enumerate(formats):
        path = os.path.join(work, f"format{i + 1}.xlsx")
        make_fixtures.currency_xlsx(path, [entry])
        sources.append(path)
    together = os.path.join(work, "all.xlsx")
    make_fixtures.currency_xlsx(together, formats)
    lo_source = [libreoffice_texts(path, work).get(1, "-") for path in sources]

    print("Steps: XLSX -> Editor.bin -> ODS -> Editor.bin -> XLSX. Text: worked out from the format "
          "with the separators of the code; LO: what LibreOffice shows.\n")
    print("| # | format code | text of the original | LO, original |")
    print("|---|---|---|---|")
    for i, (code, about) in enumerate(formats):
        print(f"| {i + 1} | `{code}` ({about}) | {code_text(code, 1234.5)} | {lo_source[i]} |")
    for label, x2t_dir in builds:
        x2t_dir = os.path.abspath(x2t_dir)
        print(f"\n### {label}\n")
        print("| # | steps | value ODS / XLSX | ODS data style | text ODS (LO) | last XLSX code | text XLSX (LO) |")
        print("|---|---|---|---|---|---|---|")
        for i, path in enumerate(sources):
            steps, ods, final, lo_ods, lo_final = run(x2t_dir, path, os.path.join(work, label, f"format{i + 1}"))
            o, x = ods.get(1), final.get(1)
            print(f"| {i + 1} | {', '.join(steps)} | {o[0] if o else '-'} / {x[0] if x else '-'} "
                  f"| {o[1] if o else '-'} | {o[2] if o else '-'} ({lo_ods.get(1, '-')}) "
                  f"| {('`' + x[1] + '`') if x else '-'} | {x[2] if x else '-'} ({lo_final.get(1, '-')}) |")
        steps, ods, final, _, _ = run(x2t_dir, together, os.path.join(work, label, "all"))
        same = [i + 1 for i in range(len(formats))
                if final.get(i + 1) and final[i + 1][1] == xlsx_cells(os.path.join(work, label, f"format{i + 1}", "final.xlsx")).get(1, (0, None))[1]] \
            if final else []
        print(f"\nAll formats in one XLSX: {', '.join(steps)}; formats that come back as from their own file: "
              f"{same or '-'}")


if __name__ == "__main__":
    main()
