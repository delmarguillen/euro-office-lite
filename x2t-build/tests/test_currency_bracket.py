#!/usr/bin/env python3
"""XLSX -> ODS: currency formats with a literal '[' after the currency token.

To get the number part of a currency format such as [$€-407]#,##0.00, x2t
10.0.0.169 erases the code from its last '[' to its last ']'. When a literal
'[' follows the token, escaped (\\[) or in quoted text (" ["), that range runs
backwards: the currency style gets wrong digits and the symbol on the wrong
side, and the conversion ends in a heap error (SIGABRT).
Patch 0022 (Euro-Office/core#462) looks for the '[' before the last ']'.

The fixture, currency-literal-bracket.xlsx, comes from Euro-Office/core#462:
cells with [$€-407]#,##0.00\\[ and [$€-407]#,##0.00" [". It is opened the way
of the app, through Editor.bin, and saved as ODS. The check, on the currency
styles NF10001 and NF10002 of styles.xml: the symbol € comes before the
number, which has 2 decimals, 1 integer digit and grouping.

Usage: test_currency_bracket.py X2T_DIR [WORK_DIR]
Needs lxml. Exit code 1 when a check fails.
"""
import os
import subprocess
import sys
import tempfile
import zipfile
from xml.sax.saxutils import escape

from lxml import etree

FIXTURES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fixtures")
NUMBER = "urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0"
STYLE = "urn:oasis:names:tc:opendocument:xmlns:style:1.0"
FORMAT = {"bin": 8192, "ods": 259}
FIXTURE = "currency-literal-bracket.xlsx"
# NF10001 is [$€-407]#,##0.00\[ and NF10002 is [$€-407]#,##0.00" [".
STYLES = ["NF10001", "NF10002"]


def convert(x2t_dir, src, dst):
    """Converts SRC to DST; "" when x2t succeeds, else what went wrong."""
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
    done = subprocess.run([exe, params], cwd=x2t_dir, env=dict(os.environ, LD_LIBRARY_PATH=x2t_dir),
                          capture_output=True, text=True, timeout=300)
    os.remove(params)
    if done.returncode != 0:
        output = (done.stderr + done.stdout).strip()[-200:]
        return f"x2t -> {os.path.basename(dst)}: exit {done.returncode}" + (f" {output}" if output else "")
    return ""


def style_problem(style):
    """"" when the currency style is € before #,##0.00, else what is wrong."""
    children = [etree.QName(child).localname for child in style]
    if "currency-symbol" not in children or "number" not in children:
        return f"children {children}"
    if children.index("currency-symbol") > children.index("number"):
        return "symbol after the number"
    symbol = style.find("{%s}currency-symbol" % NUMBER).text
    if symbol != "€":
        return f"symbol {symbol!r}"
    number = style.find("{%s}number" % NUMBER)
    found = {name: number.get("{%s}%s" % (NUMBER, name)) for name in ("decimal-places", "min-integer-digits", "grouping")}
    if found != {"decimal-places": "2", "min-integer-digits": "1", "grouping": "true"}:
        return f"number {found}"
    return ""


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="currency-bracket-")
    os.makedirs(work, exist_ok=True)
    editor_bin, ods = os.path.join(work, "Editor.bin"), os.path.join(work, "result.ods")
    problem = convert(x2t_dir, os.path.join(FIXTURES, FIXTURE), editor_bin) or convert(x2t_dir, editor_bin, ods)
    styles = {}
    if not problem:
        root = etree.fromstring(zipfile.ZipFile(ods).read("styles.xml"))
        styles = {s.get("{%s}name" % STYLE): s for s in root.iter("{%s}currency-style" % NUMBER)}
    failed = 0
    print("| currency style | result |")
    print("|---|---|")
    for name in STYLES:
        if problem:
            result = problem
        elif name not in styles:
            result = f"missing ({sorted(styles)})"
        else:
            result = style_problem(styles[name])
        failed += bool(result)
        print(f"| {name} | {'ok' if not result else 'FAIL ' + result} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
