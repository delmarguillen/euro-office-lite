#!/usr/bin/env python3
"""ODS -> XLSX and ODT -> DOCX: styles whose parents form a cycle.

An ODF style whose style:parent-style-name chain leads back to itself (A has
the parent B, B has the parent A) made x2t 10.0.0.169 walk the chain for ever
where it resolves cell properties: opening such an ODS never ends. Paragraph
and text styles with such a cycle were written to DOCX with a w:basedOn cycle.
Patch 0020 (Euro-Office/core#463) drops the parent link that closes the cycle.

The fixtures come from Euro-Office/core#463, the ODT with a chain added by
make_fixtures.py:
  - style-parent-cycle-cell.ods: cell styles A <-> B (A bold) and C -> D -> E
    -> C, an automatic style ce1 (red) with the parent A, and the cells A1 1.5
    (A), A2 2.5 (ce1) and A3 3.5 (C);
  - style-parent-cycle-paragraph.odt: paragraph styles P1 <-> P2, text styles
    T1 <-> T2, and the paragraphs "Loop start" and "Loop end", with "in a
    span" in T1; and paragraph styles Chain1 -> Chain2 -> Chain3 without a
    cycle (underline, italic, blue), used by the paragraph "Chain end".
Each is opened the way of the app, through Editor.bin, and saved as XLSX or
DOCX, with a time limit for each step: a conversion that does not end fails.
The checks:
  - XLSX: the format of each cell, taken through its style index: A1 bold, A2
    red and bold like A1, A3 bold, and only A2 red; which link of a cycle is
    dropped is not fixed, so italic only has to be the same in A1 and A2;
  - DOCX: the texts and the styles P1 and P2 are there, no w:basedOn chain
    comes back to a style it has passed, and Chain1 is based on Chain2 and
    Chain2 on Chain3, each keeps what it sets and every run of "Chain end"
    shows all three, with its character style and its own run properties put
    over what its paragraph style gives.

Usage: test_style_parent_cycle.py X2T_DIR [WORK_DIR]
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
S = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
FORMAT = {"bin": 8192, "docx": 65, "xlsx": 257}
# Each step takes about a second; the cycle made it run until it was stopped.
TIME_LIMIT = 60


def convert(x2t_dir, src, dst):
    """Converts SRC to DST; "" when x2t succeeds in time, else what went wrong."""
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
                              capture_output=True, text=True, timeout=TIME_LIMIT)
    except subprocess.TimeoutExpired:
        return f"x2t -> {os.path.basename(dst)}: still running after {TIME_LIMIT} s"
    finally:
        os.remove(params)
    if done.returncode != 0:
        output = (done.stderr + done.stdout).strip()[-200:]
        return f"x2t -> {os.path.basename(dst)}: exit {done.returncode}" + (f" {output}" if output else "")
    return ""


def save_through_bin(x2t_dir, src, dst):
    """Opens SRC as the app does (Editor.bin) and saves it as DST; "" or what went wrong."""
    editor_bin = os.path.join(os.path.dirname(dst), "Editor.bin")
    return convert(x2t_dir, src, editor_bin) or convert(x2t_dir, editor_bin, dst)


# The colours of the legacy palette that indexed="N" names, as far as a test needs them.
INDEXED = {0: "000000", 1: "FFFFFF", 2: "FF0000", 8: "000000", 9: "FFFFFF", 10: "FF0000"}
RED = "FF0000"


def cell_formats(package):
    """{cell: (value, bold, italic, colour)} of the first sheet, the font taken through the style index."""
    sheet = etree.fromstring(package.read("xl/worksheets/sheet1.xml"))
    styles = etree.fromstring(package.read("xl/styles.xml"))
    fonts = styles.findall("{%s}fonts/{%s}font" % (S, S))
    cell_xfs = styles.findall("{%s}cellXfs/{%s}xf" % (S, S))

    def on(font, tag):
        element = font.find("{%s}%s" % (S, tag))
        return element is not None and element.get("val", "1") in ("1", "true")

    def colour(font):
        element = font.find("{%s}color" % S)
        if element is None:
            return None
        if element.get("rgb"):
            return element.get("rgb")[-6:].upper()
        return INDEXED.get(int(element.get("indexed", "-1")), element.get("indexed") or element.get("theme"))

    found = {}
    for cell in sheet.iter("{%s}c" % S):
        value = cell.find("{%s}v" % S)
        font = fonts[int(cell_xfs[int(cell.get("s", "0"))].get("fontId", "0"))]
        found[cell.get("r")] = (value.text if value is not None else None, on(font, "b"), on(font, "i"), colour(font))
    return found


def xlsx_problem(xlsx):
    """"" when A1, A2 and A3 have their values and formats, else what is wrong.

    A1 has the cycle style A (bold), A2 the automatic style ce1 (red) whose parent is A, A3 the
    cycle style C (bold). Which link of a cycle is dropped is not fixed, so italic, which comes
    from the other styles of the cycles, is not checked, but A2 has to look like A1 in red."""
    found = cell_formats(zipfile.ZipFile(xlsx))
    a1, a2, a3 = (found.get(ref) for ref in ("A1", "A2", "A3"))
    if None in (a1, a2, a3) or (a1[0], a2[0], a3[0]) != ("1.5", "2.5", "3.5"):
        return f"cells {found}"
    wrong = []
    if not a1[1]:
        wrong.append("A1 is not bold")
    if not a2[1] or a2[3] != RED:
        wrong.append(f"A2 is not bold and red: bold {a2[1]}, colour {a2[3]}")
    if a2[2] != a1[2]:
        wrong.append(f"A2 is {'' if a2[2] else 'not '}italic, A1 is {'' if a1[2] else 'not '}italic")
    if not a3[1]:
        wrong.append("A3 is not bold")
    if RED in (a1[3], a3[3]):
        wrong.append("A1 or A3 is red")
    return "; ".join(wrong)


def based_on_cycle(styles):
    """The first w:basedOn chain of word/styles.xml that comes back to a style it has passed, or []."""
    based_on = {}
    for style in styles.iter("{%s}style" % W):
        link = style.find("{%s}basedOn" % W)
        if link is not None:
            based_on[style.get("{%s}styleId" % W)] = link.get("{%s}val" % W)
    for start in based_on:
        seen = []
        style = start
        while style in based_on:
            if style in seen:
                return seen + [style]
            seen.append(style)
            style = based_on[style]
    return []


# The chain without a cycle: each style, the style it is based on and what it sets itself.
CHAIN = [("Chain1", "Chain2", "u"), ("Chain2", "Chain3", "i"), ("Chain3", None, "color")]
CHAIN_RUN = {"u": "single", "i": "on", "color": "0000FF"}


def run_property(element, tag):
    """The value of the run property TAG that ELEMENT (w:style or w:r) sets itself, or None."""
    rpr = element.find("{%s}rPr" % W)
    found = rpr.find("{%s}%s" % (W, tag)) if rpr is not None else None
    if found is None:
        return None
    value = found.get("{%s}val" % W)
    if tag == "i":
        # An on/off property: val="0", "false" or "off" turns it off; no val or any other value, on.
        return "off" if (value or "").lower() in ("0", "false", "off") else "on"
    return value.upper() if tag == "color" else value


def chain_problem(styles, document):
    """"" when the styles of CHAIN are based on each other as in the ODT and keep what they set,
    and "Chain end" gets all of it through its style, else what is wrong."""
    by_name = {s.find("{%s}name" % W).get("{%s}val" % W): s for s in styles.iter("{%s}style" % W)
               if s.find("{%s}name" % W) is not None}
    name_of = {s.get("{%s}styleId" % W): name for name, s in by_name.items()}
    wrong = []
    for name, parent, tag in CHAIN:
        style = by_name.get(name)
        if style is None:
            wrong.append(f"no style {name}")
            continue
        based = style.find("{%s}basedOn" % W)
        based = name_of.get(based.get("{%s}val" % W)) if based is not None else None
        if parent and based != parent:
            wrong.append(f"{name} is based on {based}, not {parent}")
        if run_property(style, tag) != CHAIN_RUN[tag]:
            wrong.append(f"{name} has {tag} {run_property(style, tag)}, not {CHAIN_RUN[tag]}")
    paragraph = next((p for p in document.iter("{%s}p" % W) if "".join(p.itertext()) == "Chain end"), None)
    style = paragraph.find("{%s}pPr/{%s}pStyle" % (W, W)) if paragraph is not None else None
    if style is None or name_of.get(style.get("{%s}val" % W)) != "Chain1":
        wrong.append("Chain end does not use Chain1")
        return "; ".join(wrong)
    by_id = {s.get("{%s}styleId" % W): s for s in styles.iter("{%s}style" % W)}
    inherited = chain_properties(style.get("{%s}val" % W), by_id)
    runs = [r for r in paragraph.iter("{%s}r" % W) if "".join(r.itertext())]
    if not runs:
        wrong.append("Chain end has no run with text")
    for run in runs:
        shown = shown_properties(run, inherited, by_id)
        if shown != CHAIN_RUN:
            wrong.append(f"Chain end shows {shown} in the run {''.join(run.itertext())!r}, not {CHAIN_RUN}")
    return "; ".join(wrong)


def chain_properties(style_id, by_id):
    """Each run property of CHAIN_RUN from the first style of the w:basedOn chain from STYLE_ID that sets it."""
    effective, seen = {tag: None for tag in CHAIN_RUN}, set()
    while style_id in by_id and style_id not in seen:
        seen.add(style_id)
        element = by_id[style_id]
        for tag in CHAIN_RUN:
            if effective[tag] is None:
                effective[tag] = run_property(element, tag)
        based = element.find("{%s}basedOn" % W)
        style_id = based.get("{%s}val" % W) if based is not None else None
    return effective


def shown_properties(run, inherited, by_id):
    """What RUN shows: INHERITED from the paragraph style, then its character style, then what it
    sets itself, each over the one before."""
    shown = dict(inherited)
    run_style = run.find("{%s}rPr/{%s}rStyle" % (W, W))
    layers = [chain_properties(run_style.get("{%s}val" % W), by_id)] if run_style is not None else []
    layers.append({tag: run_property(run, tag) for tag in CHAIN_RUN})
    for layer in layers:
        shown.update({tag: value for tag, value in layer.items() if value is not None})
    return shown


def docx_problem(docx):
    """"" when the texts and styles are there, there is no w:basedOn cycle and the chain is whole,
    else what is wrong."""
    package = zipfile.ZipFile(docx)
    document = etree.fromstring(package.read("word/document.xml"))
    text = "".join(document.itertext())
    missing = [t for t in ("Loop start", "Loop end", "in a span", "Chain end") if t not in text]
    if missing:
        return f"text {missing} lost"
    styles = etree.fromstring(package.read("word/styles.xml"))
    names = {n.get("{%s}val" % W) for n in styles.iter("{%s}name" % W)}
    if not {"P1", "P2"} <= names:
        return f"style P1 or P2 lost ({sorted(names)})"
    cycle = based_on_cycle(styles)
    if cycle:
        return "w:basedOn cycle " + " -> ".join(cycle)
    return chain_problem(styles, document)


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="style-parent-cycle-")
    failed = 0
    print("| case | result |")
    print("|---|---|")
    for name, ext, check in (("style-parent-cycle-cell.ods", "xlsx", xlsx_problem),
                             ("style-parent-cycle-paragraph.odt", "docx", docx_problem)):
        out = os.path.join(work, name.rsplit(".", 1)[0], "result." + ext)
        os.makedirs(os.path.dirname(out), exist_ok=True)
        problem = save_through_bin(x2t_dir, os.path.join(FIXTURES, name), out) or check(out)
        failed += bool(problem)
        print(f"| {name} -> {ext.upper()} | {'ok' if not problem else 'FAIL ' + problem} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
