#!/usr/bin/env python3
"""RTF -> DOCX: form fields keep their data and the text around them.

In x2t 10.0.0.169 RtfFieldInstReader::ExecuteCommand runs off the end of a
bool function after \\formfield and \\ffdeftext. What it returns then depends
on the compiler: where it is false, the form field group is skipped a second
time and the import aborts (std::length_error, or "stack smashing detected"
with GCC 16). The reader also looks for \\fftypetx instead of \\fftypetxt, so
a text form field loses its type (number, date, ...). Patch 0021
(Euro-Office/core#471) fixes both.

The fixtures are the RTF of the tests of Euro-Office/core#471:
  - rtf-formfield-text.rtf: a text form field "A" with the result "result",
    then a paragraph "after";
  - rtf-formfield-checkbox.rtf: a check box "Check1", as Word writes it,
    then "after";
  - rtf-formfield-deftext.rtf: \\ffdeftext "dflt" in the field instruction,
    which is skipped, then "result" and "after";
  - rtf-formfield-type.rtf: a text form field "N" of type number (\\fftypetxt1).
Each is opened the way of the app, through Editor.bin, and saved as DOCX. The
checks are those of Euro-Office/core#471 on word/document.xml.

Usage: test_rtf_formfield.py X2T_DIR [WORK_DIR]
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
W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
FORMAT = {"bin": 8192, "docx": 65}


def ff_name(name):
    return lambda doc: any(n.get("{%s}val" % W) == name for n in doc.iter("{%s}ffData" % W) for n in n.iter("{%s}name" % W))


def has(tag):
    return lambda doc: doc.find(".//{%s}%s" % (W, tag)) is not None


def text_run(text):
    return lambda doc: any(t.text == text for t in doc.iter("{%s}t" % W))


def instruction(text):
    return lambda doc: text in "".join(i.text or "" for i in doc.iter("{%s}instrText" % W))


def no_text(text):
    return lambda doc: text not in "".join(doc.itertext())


def text_type(value):
    return lambda doc: any(t.get("{%s}val" % W) == value for t in doc.iter("{%s}textInput" % W) for t in t.iter("{%s}type" % W))


# What word/document.xml must have, by fixture: (what, check).
CASES = {
    "rtf-formfield-text.rtf": [("w:ffData", has("ffData")), ("form field A", ff_name("A")),
                               ("FORMTEXT", instruction("FORMTEXT")), ("result", text_run("result")),
                               ("after", text_run("after"))],
    "rtf-formfield-checkbox.rtf": [("w:checkBox", has("checkBox")), ("form field Check1", ff_name("Check1")),
                                   ("after", text_run("after"))],
    "rtf-formfield-deftext.rtf": [("no dflt", no_text("dflt")), ("result", text_run("result")),
                                  ("after", text_run("after"))],
    "rtf-formfield-type.rtf": [("text input of type number", text_type("number"))],
}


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


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="rtf-formfield-")
    failed = 0
    print("| case | result |")
    print("|---|---|")
    for name, checks in CASES.items():
        folder = os.path.join(work, name.rsplit(".", 1)[0])
        os.makedirs(folder, exist_ok=True)
        editor_bin, docx = os.path.join(folder, "Editor.bin"), os.path.join(folder, "result.docx")
        problem = convert(x2t_dir, os.path.join(FIXTURES, name), editor_bin) or convert(x2t_dir, editor_bin, docx)
        if not problem:
            document = etree.fromstring(zipfile.ZipFile(docx).read("word/document.xml"))
            lost = [what for what, check in checks if not check(document)]
            problem = f"missing: {', '.join(lost)}" if lost else ""
        failed += bool(problem)
        print(f"| {name} | {'ok' if not problem else 'FAIL ' + problem} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
