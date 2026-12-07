#!/usr/bin/env python3
"""PPTX -> ODP: a body placeholder without type and index keeps its place and size.

A placeholder written as <p:ph/>, as LibreOffice exports the content placeholder
of its layouts, is a body placeholder. x2t 10.0.0.169 does not look for it in
the layout, so the frame has no geometry in the ODP and comes back to PPTX as
1 pt by 1 pt at the top left corner. Patch 0015 fixes it.

The fixtures are one "Title and Content" slide whose body holds "Body bullet":
placeholder-idx.pptx as PowerPoint writes it (<p:ph idx="1"/>) and
placeholder-bare.pptx with <p:ph/> on the slide and on the layout. Each goes
the way of the app, through Editor.bin, to ODP and back to PPTX. The checks:
  - the body frame of the ODP has svg:x, svg:y, svg:width and svg:height,
    the same as the one of placeholder-idx.pptx;
  - the body of the PPTX that comes back is larger than 1 pt by 1 pt, and the
    same as the one of placeholder-idx.pptx.

Usage: test_body_placeholder.py X2T_DIR [WORK_DIR]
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
DRAW = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
SVG = "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
P = "http://schemas.openxmlformats.org/presentationml/2006/main"
A = "http://schemas.openxmlformats.org/drawingml/2006/main"
FORMAT = {"bin": 8192, "pptx": 129, "odp": 131}
BODY_TEXT = "Body bullet"
ONE_POINT = 12700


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


def odp_body_geometry(odp):
    """x, y, width and height of the frame of the first slide that holds the body text."""
    root = etree.fromstring(zipfile.ZipFile(odp).read("content.xml"))
    page = root.find(".//{%s}page" % DRAW)
    for frame in page.iter("{%s}frame" % DRAW):
        if BODY_TEXT in "".join(frame.itertext()):
            return tuple(frame.get("{%s}%s" % (SVG, name)) for name in ("x", "y", "width", "height"))
    return None


def pptx_body_geometry(pptx):
    """Offset and extent of the shape of the first slide that holds the body text, in EMU."""
    root = etree.fromstring(zipfile.ZipFile(pptx).read("ppt/slides/slide1.xml"))
    for shape in root.iter("{%s}sp" % P):
        if BODY_TEXT not in "".join(shape.itertext()):
            continue
        offset = shape.find(".//{%s}xfrm/{%s}off" % (A, A))
        extent = shape.find(".//{%s}xfrm/{%s}ext" % (A, A))
        if offset is None or extent is None:
            return None
        return (int(offset.get("x")), int(offset.get("y")), int(extent.get("cx")), int(extent.get("cy")))
    return None


def cycle(x2t_dir, work, name):
    """The ODP of a fixture and the PPTX saved from that ODP."""
    folder = os.path.join(work, name.rsplit(".", 1)[0])
    odp = os.path.join(folder, "s1.odp")
    final = os.path.join(folder, "final.pptx")
    save_through_bin(x2t_dir, os.path.join(FIXTURES, name), odp, "open")
    save_through_bin(x2t_dir, odp, final, "reopen")
    return odp_body_geometry(odp), pptx_body_geometry(final)


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="body-placeholder-")
    idx_odp, idx_pptx = cycle(x2t_dir, work, "placeholder-idx.pptx")
    bare_odp, bare_pptx = cycle(x2t_dir, work, "placeholder-bare.pptx")
    checks = [
        ("<p:ph idx=\"1\"/>: body frame of the ODP has a geometry", idx_odp is not None and None not in idx_odp),
        ("<p:ph/>: body frame of the ODP has a geometry", bare_odp is not None and None not in bare_odp),
        ("<p:ph/>: the same geometry in the ODP as <p:ph idx=\"1\"/>", bare_odp == idx_odp),
        ("<p:ph/>: body of the PPTX larger than 1 pt", bare_pptx is not None and min(bare_pptx[2:]) > ONE_POINT),
        ("<p:ph/>: the same body in the PPTX as <p:ph idx=\"1\"/>", bare_pptx == idx_pptx),
    ]
    print(f"ODP body frame (x, y, width, height): idx `{idx_odp}`, bare `{bare_odp}`")
    print(f"PPTX body (x, y, cx, cy): idx `{idx_pptx}`, bare `{bare_pptx}`")
    print()
    print("| check | result |")
    print("|---|---|")
    failed = 0
    for title, passed in checks:
        failed += not passed
        print(f"| {title} | {'ok' if passed else 'FAIL'} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
