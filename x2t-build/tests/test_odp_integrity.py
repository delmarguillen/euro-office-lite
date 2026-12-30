#!/usr/bin/env python3
"""Check ODP comments and shape/text destinations through the presentation editor.

Usage: test_odp_integrity.py X2T_DIR [WORK_DIR]
"""
from pathlib import Path
import posixpath
import sys
import tempfile
import zipfile

from lxml import etree as ET

from test_body_placeholder import convert, save_through_bin

BLANK = Path(__file__).resolve().parents[2] / "src-tauri/templates/blank.odp"
RID = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id"
HREF = "{http://www.w3.org/1999/xlink}href"
NAME = "{urn:oasis:names:tc:opendocument:xmlns:drawing:1.0}name"


def rewrite(source, output, change):
    with zipfile.ZipFile(source) as src, zipfile.ZipFile(output, "w") as dst:
        for entry in src.infolist():
            dst.writestr(entry, change(entry.filename, src.read(entry)))


EXTERNAL = "https://example.invalid/test"


def fixture(output, order, annotation, controls=False):
    actions = {"A": ("show", "#Slide_2")}
    if "X" in order:
        actions["C"] = ("show", "#New")
    if controls:
        actions.update(B=("none", "#Slide_2"), C=("show", "#Missing"), D=("show", EXTERNAL))

    def page(label):
        click = ""
        content = label
        note = ""
        if label in actions:
            action, href = actions[label]
            click = ('<office:event-listeners><presentation:event-listener '
                     f'script:event-name="dom:click" presentation:action="{action}" '
                     f'xlink:href="{href}" xlink:type="simple" xlink:show="embed" '
                     'xlink:actuate="onRequest"/></office:event-listeners>')
        if label == "B":
            note = (f'<{annotation}:annotation svg:x="10pt" svg:y="10pt" office:name="comment_1">'
                    '<dc:date>2026-01-01T00:00:00Z</dc:date><text:p>Review B</text:p>'
                    f'</{annotation}:annotation>')
        if label == "E":
            content = '<text:a xlink:type="simple" xlink:href="#Slide_2">E</text:a>'
        names = dict(A="Slide_1", B="Slide_2", C="Slide_2_1", D="Slide_4", E="Slide_5", X="New")
        return (f'<draw:page draw:name="{names[label]}" draw:style-name="dp3" '
                'draw:master-page-name="Blank_title" presentation:presentation-page-layout-name="AL1">'
                '<draw:frame draw:name="Text" svg:width="20cm" svg:height="12cm" svg:x="0cm" svg:y="0cm">'
                f'<draw:text-box>{click}<text:p text:style-name="P2"><text:span text:style-name="T1">{content}</text:span></text:p></draw:text-box></draw:frame>'
                f'{note}</draw:page>')

    def change(name, data):
        if name != "content.xml":
            return data
        start = data.index(b"<draw:page ")
        end = data.index(b"</draw:page>", start) + len(b"</draw:page>")
        return data[:start] + "".join(map(page, order)).encode() + data[end:]

    rewrite(BLANK, output, change)


def relationships(archive, part, slides_only=False):
    parent, filename = posixpath.split(part)
    xml = ET.fromstring(archive.read(f"{parent}/_rels/{filename}.rels"))
    return {r.get("Id"): posixpath.normpath(posixpath.join(parent, r.get("Target"))).lstrip("/")
            for r in xml if r.get("TargetMode") != "External"
            and (not slides_only or r.get("Type").endswith("/slide"))}


def inspect(path, order):
    with zipfile.ZipFile(path) as z:
        main = "ppt/presentation.xml"
        rels = relationships(z, main)
        deck = ET.fromstring(z.read(main))
        parts = [rels[item.get(RID)] for item in deck.findall("./{*}sldIdLst/{*}sldId")]
        slides = {part: ET.fromstring(z.read(part)) for part in parts}
        labels = {part: "".join(el.text or "" for el in slide.findall(".//{*}t"))
                  for part, slide in slides.items()}
        assert list(labels.values()) == list(order), labels
        notes, jumps = [], []
        for part, slide in slides.items():
            rels = relationships(z, part)
            for target in rels.values():
                if target.startswith("ppt/comments/"):
                    doc = ET.fromstring(z.read(target))
                    notes.extend((labels[part], el.text) for el in doc.findall(".//{*}text"))
            internal = relationships(z, part, slides_only=True)
            for kind in ("cNvPr", "rPr"):
                for click in slide.findall(".//{*}" + kind + "/{*}hlinkClick"):
                    rid = click.get(RID)
                    dest = labels.get(internal.get(rid))
                    jumps.append((labels[part], kind, dest, click.get("action")))
        return notes, jumps, parts


def check(path, order, errors):
    notes, jumps, _ = inspect(path, order)
    if notes != [("B", "Review B")]:
        errors.append(f"{path.name}: comments {notes}")
    expected = [("A", "cNvPr", "B")]
    if "X" in order:
        expected.append(("C", "cNvPr", "X"))
    expected.append(("E", "rPr", "B"))
    if jumps != [(*link, "ppaction://hlinksldjump") for link in expected]:
        errors.append(f"{path.name}: links {jumps}")


def check_controls(path, errors):
    # A non-show action must not become a jump. Preserve the existing external
    # targets for an unresolved fragment and a URL without following either.
    _, _, parts = inspect(path, "ABCDE")
    with zipfile.ZipFile(path) as z:
        for part, expected in zip(parts[1:4], ([], ["Missing"], [EXTERNAL])):
            parent, filename = posixpath.split(part)
            rels = ET.fromstring(z.read(f"{parent}/_rels/{filename}.rels"))
            external = {r.get("Id"): r.get("Target") for r in rels
                        if r.get("TargetMode") == "External" and r.get("Type").endswith("/hyperlink")}
            slide = ET.fromstring(z.read(part))
            clicks = slide.findall(".//{*}hlinkClick")
            if any(c.get("action") for c in clicks) or [external.get(c.get(RID)) for c in clicks] != expected:
                errors.append(f"{path.name}: unexpected action or link on {part}")


def inserted(source, output, order):
    # Model an insertion before B. The new slide has no name and the later
    # named slides already own both Slide_2 and a possible fallback Slide_2_1.
    _, _, parts = inspect(source, order)

    def change(name, data):
        if name != parts[order.index("X")]:
            return data
        slide = ET.fromstring(data)
        slide.find("./{*}cSld").attrib.pop("name", None)
        return ET.tostring(slide, encoding="UTF-8", xml_declaration=True)

    rewrite(source, output, change)


def run(exe, folder):
    folder.mkdir(parents=True, exist_ok=True)
    errors = []
    for label, order, namespace in (("controls", "ABCDE", "office"),
                                     ("normal", "ABCDE", "office"),
                                     ("legacy", "ABCDE", "officeooo"),
                                     ("insert", "AXBCDE", "office")):
        case = folder / label
        case.mkdir(exist_ok=True)
        src = case / "source.odp"
        fixture(src, order, namespace, controls=label == "controls")
        direct = case / (label + "-direct.pptx")
        via = case / (label + "-via.pptx")
        convert(exe, str(src), str(direct))
        save_through_bin(exe, str(src), str(via), "open")
        if label == "controls":
            check_controls(direct, errors)
            check_controls(via, errors)
            continue
        check(direct, order, errors)
        check(via, order, errors)
        if label == "legacy":
            continue
        if label == "insert":
            unnamed = case / "inserted.pptx"
            inserted(via, unnamed, order)
            via = unnamed
        saved = case / "saved.odp"
        save_through_bin(exe, str(via), str(saved), "write")
        with zipfile.ZipFile(saved) as z:
            doc = ET.fromstring(z.read("content.xml"))
            pages = doc.findall(".//{*}presentation/{*}page")
            names = [p.get(NAME) for p in pages]
            if (len(set(names)) != len(order) or not all(names)
                    or names[order.index("B")] != "Slide_2" or names[order.index("C")] != "Slide_2_1"):
                errors.append(f"{label}: page names {names}")
            links = [("event-listener", "A", "B"), ("a", "E", "B")]
            if label == "insert":
                links.append(("event-listener", "C", "X"))
            for tag, origin, target in links:
                pos = order.index(origin)
                targets = [e.get(HREF) for e in pages[pos].findall(".//{*}" + tag)]
                if targets != [f"#{names[order.index(target)]}"]:
                    errors.append(f"{label}: {origin} {tag} {targets}")
        reopened = case / (label + "-reopened.pptx")
        save_through_bin(exe, str(saved), str(reopened), "reopen")
        check(reopened, order, errors)
    if errors:
        raise AssertionError("\n".join(errors))
    print("ODP: standard and legacy comments, shape and text links, unique names after insertion: OK")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        run(str(Path(sys.argv[1]).resolve()), Path(sys.argv[2] if len(sys.argv) > 2 else tmp).resolve())
