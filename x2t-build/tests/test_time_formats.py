#!/usr/bin/env python3
"""XLSX -> ODS: hh:mm and [h]:mm:ss stay time formats.

x2t 10.0.0.169 takes a custom format with two parts of a time and no date,
such as hh:mm, for no known type and writes no data style for it, and writes
the bracket of [h]:mm:ss as text. Both cells come back as General: 08:05
shows as 0.336805555555556. mm:ss, which the reader writes as a custom
format, lost its style in the same way on the second save. Patch 0017 fixes
it: hh:mm becomes a number:time-style, and [h]:mm:ss one with
number:truncate-on-overflow="false", which the reader turns back into [h].

The fixture, time-formats.xlsx, has one cell per time format. It goes the way
of the app, through Editor.bin, to XLSX, and to ODS twice and back to XLSX.
The check: each cell has the same format after the two ODS as after the XLSX,
but for one thing the reader always does: it writes the hours as hh, also for h.

Usage: test_time_formats.py X2T_DIR [WORK_DIR]
Needs openpyxl. Exit code 1 when a check fails.
"""
import os
import subprocess
import sys
import tempfile
from xml.sax.saxutils import escape

import openpyxl

FIXTURE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fixtures", "time-formats.xlsx")
FORMAT = {"bin": 8192, "xlsx": 257, "ods": 259}
def same_format(expected, found):
    """Whether two formats are the same once h and hh are taken as one."""
    return expected.replace("hh", "h") == found.replace("hh", "h")


def convert(x2t_dir, src, dst):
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
        raise SystemExit(f"x2t {src} -> {dst}: exit {done.returncode} {done.stderr}{done.stdout}")


def save_through_bin(x2t_dir, src, dst, step):
    """Opens SRC as the app does (Editor.bin) and saves it as DST."""
    folder = os.path.join(os.path.dirname(dst), step)
    os.makedirs(folder, exist_ok=True)
    editor_bin = os.path.join(folder, "Editor.bin")
    convert(x2t_dir, src, editor_bin)
    convert(x2t_dir, editor_bin, dst)


def formats(xlsx):
    """The number format of each cell of column A."""
    sheet = openpyxl.load_workbook(xlsx).active
    return [row[0].number_format for row in sheet.iter_rows(min_col=1, max_col=1)]


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="time-formats-")
    ooxml, first, second, odf = (os.path.join(work, f) for f in ("ooxml.xlsx", "s1.ods", "s2.ods", "odf.xlsx"))
    save_through_bin(x2t_dir, FIXTURE, ooxml, "open-ooxml")
    save_through_bin(x2t_dir, FIXTURE, first, "open-odf")
    save_through_bin(x2t_dir, first, second, "reopen")
    save_through_bin(x2t_dir, second, odf, "final")
    failed = 0
    print("| cell | after XLSX | after two ODS | result |")
    print("|---|---|---|---|")
    for row, (expected, found) in enumerate(zip(formats(ooxml), formats(odf)), start=1):
        if expected == found:
            result = "ok"
        elif same_format(expected, found):
            result = "ok, h as hh"
        else:
            result = "FAIL"
            failed += 1
        print(f"| A{row} | `{expected}` | `{found}` | {result} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
