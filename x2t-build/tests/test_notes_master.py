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
The themes of notes-python-pptx.pptx have names and colours of their own (see
make_fixtures.py), so that the theme a master ends up with can be told apart.
Each is opened the way of the app, through Editor.bin, and saved as PPTX and
as ODP. The checks:
  - PPTX: the notes slide has the text and uses notesMaster1.xml, which
    presentation.xml lists; the r:id of each p:sldMasterId of presentation.xml
    is a slideMaster relationship to a part of the package that is a
    p:sldMaster; each slide master and the notes master has one
    theme, a part of the package, and the notes master shares none with a
    slide master; the slide master of notes-python-pptx.pptx keeps the name
    and colours of the theme of the file; where Editor.bin has no notes
    master, the theme of the notes master is a new part, after the slide
    themes, used by the notes master alone and with other colours than the
    slides; each theme, slide master, notes master and notes slide has an
    Override with its exact content type, and each such Override names a
    part of the package;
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
A = "http://schemas.openxmlformats.org/drawingml/2006/main"
SLIDE_MASTER_REL = R + "/slideMaster"
# new_notes_theme: Editor.bin has no notes master, so the notes master is made on saving and needs
# a theme of its own; slide_theme: the theme of the fixture the slide master has to keep.
CASES = {
    "notes-bareframe.odp": {"new_notes_theme": True, "slide_theme": None},
    "notesmaster-bareframe.odp": {"new_notes_theme": False, "slide_theme": None},
    "notes-python-pptx.pptx": {"new_notes_theme": True, "slide_theme": "ppt/theme/theme1.xml"},
}
CONTENT_TYPES = {
    "ppt/theme/": "application/vnd.openxmlformats-officedocument.theme+xml",
    "ppt/slideMasters/": "application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml",
    "ppt/notesMasters/": "application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml",
    "ppt/notesSlides/": "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml",
}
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


def theme_properties(package, part):
    """(name, colours) of the theme PART: what a master takes from its theme."""
    theme = etree.fromstring(package.read(part))
    scheme = theme.find(".//{%s}clrScheme" % A)
    colours = []
    for slot in scheme if scheme is not None else []:
        colour = slot[0] if len(slot) else None
        colours.append((etree.QName(slot).localname,
                        None if colour is None else colour.get("val") if colour.get("lastClr") is None else colour.get("lastClr")))
    return theme.get("name"), colours


def content_type_problem(package):
    """"" when each part of a kind in CONTENT_TYPES has an Override with its exact type, and each such
    Override names a part of the package, else what is wrong."""
    names = set(package.namelist())
    overrides = {o.get("PartName").lstrip("/"): o.get("ContentType")
                 for o in etree.fromstring(package.read("[Content_Types].xml")).iter("{%s}Override" % CT)}
    wrong = []
    for prefix, content_type in CONTENT_TYPES.items():
        for part in sorted(n for n in names | set(overrides) if n.startswith(prefix) and n.endswith(".xml")):
            if part not in names:
                wrong.append(f"Override for {part}, which is not in the package")
            elif overrides.get(part) != content_type:
                wrong.append(f"{part} has the content type {overrides.get(part)}")
    return "; ".join(wrong)


def pptx_problem(pptx, case):
    """"" when the notes slide, the masters, their themes and the content types are right, else what is wrong."""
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
    notes_theme = themes[0]
    slide_masters, wrong = listed_slide_masters(package)
    if wrong:
        return wrong
    slide_themes = []
    for slide_master in slide_masters:
        themes = rel_targets(package, slide_master, THEME_REL)
        if len(themes) != 1 or themes[0] not in names:
            return f"the theme of {slide_master} is {themes}"
        slide_themes.append(themes[0])
    if notes_theme in slide_themes:
        return f"the notes master shares the theme {notes_theme} of a slide master"
    source = CASES[case]
    if source["slide_theme"]:
        # The slide master has to keep the theme of the file, not take the one of the notes.
        want = theme_properties(zipfile.ZipFile(os.path.join(FIXTURES, case)), source["slide_theme"])
        found = theme_properties(package, slide_themes[0])
        if found != want:
            return f"the slide theme {slide_themes[0]} is {found[0]} {dict(found[1])}, not {want[0]} {dict(want[1])}"
    if source["new_notes_theme"]:
        # Without a notes master in Editor.bin the notes master gets a default theme in a part of its
        # own: after the themes of the binary, used by nothing else, and not the colours of the slides.
        users = [rels for rels in names if rels.endswith(".rels") and any(
            posixpath.normpath(posixpath.join(posixpath.dirname(posixpath.dirname(rels)), rel.get("Target"))) == notes_theme
            for rel in etree.fromstring(package.read(rels)).iter("{%s}Relationship" % REL))]
        if users != ["ppt/notesMasters/_rels/notesMaster1.xml.rels"]:
            return f"{notes_theme} is used by {users}, not only by the notes master"
        if theme_number(notes_theme) <= max(theme_number(t) for t in slide_themes):
            return f"the notes theme {notes_theme} is not a new part after the slide themes {slide_themes}"
        if any(theme_properties(package, t)[1] == theme_properties(package, notes_theme)[1] for t in slide_themes):
            return f"the notes theme {notes_theme} has the colours of a slide theme"
    return content_type_problem(package)


def listed_slide_masters(package):
    """(slide masters, "") of the p:sldMasterId of presentation.xml, each r:id resolved against the
    relationships of presentation.xml; ([], what is wrong) when one does not lead to a slide master."""
    presentation = "ppt/presentation.xml"
    rels_part = "ppt/_rels/presentation.xml.rels"
    if rels_part not in package.namelist():
        return [], "presentation.xml has no relationships"
    relationships = {rel.get("Id"): rel for rel in etree.fromstring(package.read(rels_part)).iter("{%s}Relationship" % REL)}
    ids = etree.fromstring(package.read(presentation)).findall("{%s}sldMasterIdLst/{%s}sldMasterId" % (P, P))
    if not ids:
        return [], "presentation.xml lists no slide master"
    masters = []
    for master_id in ids:
        rid = master_id.get("{%s}id" % R)
        rel = relationships.get(rid)
        if rel is None:
            return [], f"p:sldMasterId {rid} has no relationship"
        if rel.get("Type") != SLIDE_MASTER_REL or rel.get("TargetMode") == "External":
            return [], f"p:sldMasterId {rid} is a {rel.get('Type')} relationship"
        target = rel.get("Target")
        part = target.lstrip("/") if target.startswith("/") else posixpath.normpath(posixpath.join("ppt", target))
        if part not in package.namelist():
            return [], f"p:sldMasterId {rid} names {part}, which is not in the package"
        master = etree.fromstring(package.read(part))
        if master.tag != "{%s}sldMaster" % P or master.find("{%s}cSld" % P) is None:
            return [], f"{part} is not a slide master with p:cSld"
        masters.append(part)
    return masters, ""


def theme_number(part):
    """N of ppt/theme/themeN.xml."""
    return int(posixpath.basename(part)[len("theme"):-len(".xml")])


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
        for ext, check in (("pptx", lambda out: pptx_problem(out, name)), ("odp", odp_problem)):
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
