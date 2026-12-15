#!/usr/bin/env python3
"""PPTX/ODP: saving a presentation whose Editor.bin has notes but no notes master.

When the Editor.bin of a presentation has notes slides but no notes master,
x2t 10.0.0.169 still writes a notes master on saving and takes its theme from
an empty list: saving to PPTX, and to ODP, which goes through PPTX, ends in
SIGSEGV. Patch 0019 (Euro-Office/core#472) gives that notes master a default
theme of its own.

The fixtures, each with one slide and the speaker notes "Note":
  - notes-bareframe.odp: master page without <presentation:notes>, as
    Calligra Stage writes it (from Euro-Office/core#472);
  - notesmaster-bareframe.odp: the same with a notes master, a control that
    passes also without the patch (from Euro-Office/core#472);
  - notes-python-pptx.pptx: a "Title and Content" slide with notes, as
    python-pptx 1.0 writes it; its Editor.bin loses the notes master too.
Each is opened the way of the app, through Editor.bin, and saved as PPTX and
as ODP. The checks:
  - PPTX: the notes slide has the text and uses notesMaster1.xml, which
    presentation.xml lists; the theme of the notes master is a part of the
    package with a content type;
  - ODP: the slide has <presentation:notes> with the text.

Usage: test_notes_master.py X2T_DIR [WORK_DIR]
Needs lxml. Exit code 1 when a check fails.
"""
import os
import posixpath
import subprocess
import sys
import tempfile
import zipfile
from xml.sax.saxutils import escape

from lxml import etree

FIXTURES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fixtures")
REL = "http://schemas.openxmlformats.org/package/2006/relationships"
CT = "http://schemas.openxmlformats.org/package/2006/content-types"
P = "http://schemas.openxmlformats.org/presentationml/2006/main"
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PRESENTATION = "urn:oasis:names:tc:opendocument:xmlns:presentation:1.0"
OFFICE = "urn:oasis:names:tc:opendocument:xmlns:office:1.0"
THEME_REL = R + "/theme"
NOTES_MASTER_REL = R + "/notesMaster"
FORMAT = {"bin": 8192, "pptx": 129, "odp": 131}
CASES = ["notes-bareframe.odp", "notesmaster-bareframe.odp", "notes-python-pptx.pptx"]
NOTE = "Note"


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


def rel_targets(package, part, rel_type):
    """Targets of the relationships of PART with REL_TYPE, as part names."""
    folder, name = posixpath.split(part)
    rels = posixpath.join(folder, "_rels", name + ".rels")
    if rels not in package.namelist():
        return []
    root = etree.fromstring(package.read(rels))
    return [posixpath.normpath(posixpath.join(folder, rel.get("Target")))
            for rel in root.iter("{%s}Relationship" % REL) if rel.get("Type") == rel_type]


def pptx_problem(pptx):
    """"" when the notes slide, its notes master and its theme are right, else what is wrong."""
    package = zipfile.ZipFile(pptx)
    names = package.namelist()
    notes = "ppt/notesSlides/notesSlide1.xml"
    master = "ppt/notesMasters/notesMaster1.xml"
    if notes not in names:
        return "no notes slide"
    if NOTE not in "".join(etree.fromstring(package.read(notes)).itertext()):
        return "the notes slide has no text"
    if rel_targets(package, notes, NOTES_MASTER_REL) != [master]:
        return f"the notes slide uses {rel_targets(package, notes, NOTES_MASTER_REL)}"
    if master not in names:
        return "no notes master"
    if master not in rel_targets(package, "ppt/presentation.xml", NOTES_MASTER_REL):
        return "presentation.xml does not list the notes master"
    if etree.fromstring(package.read("ppt/presentation.xml")).find(".//{%s}notesMasterId" % P) is None:
        return "presentation.xml has no p:notesMasterId"
    themes = rel_targets(package, master, THEME_REL)
    if len(themes) != 1 or themes[0] not in names:
        return f"the theme of the notes master is {themes}"
    overrides = {o.get("PartName") for o in etree.fromstring(package.read("[Content_Types].xml")).iter("{%s}Override" % CT)}
    missing = [part for part in (notes, master, themes[0]) if "/" + part not in overrides]
    if missing:
        return f"no content type for {missing}"
    return ""


def odp_problem(odp):
    """"" when the slide has its notes with the text, else what is wrong."""
    content = etree.fromstring(zipfile.ZipFile(odp).read("content.xml"))
    notes = content.findall(".//{%s}presentation//{%s}notes" % (OFFICE, PRESENTATION))
    if not notes:
        return "no presentation:notes"
    if not any(NOTE in "".join(n.itertext()) for n in notes):
        return "the notes have no text"
    return ""


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    x2t_dir = os.path.abspath(sys.argv[1])
    work = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="notes-master-")
    failed = 0
    print("| case | PPTX | ODP |")
    print("|---|---|---|")
    for name in CASES:
        folder = os.path.join(work, name.rsplit(".", 1)[0])
        cells = []
        editor_bin = os.path.join(folder, "open", "Editor.bin")
        os.makedirs(os.path.dirname(editor_bin), exist_ok=True)
        opened = convert(x2t_dir, os.path.join(FIXTURES, name), editor_bin)
        for ext, check in (("pptx", pptx_problem), ("odp", odp_problem)):
            # Each save gets its own folder, so that none sees what another one unpacked.
            out = os.path.join(folder, ext, "result." + ext)
            os.makedirs(os.path.dirname(out), exist_ok=True)
            problem = opened or convert(x2t_dir, editor_bin, out) or check(out)
            failed += bool(problem)
            cells.append("ok" if not problem else f"FAIL {problem}")
        print(f"| {name} | {' | '.join(cells)} |")
    print(f"\n{failed} failed" if failed else "\nall passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
