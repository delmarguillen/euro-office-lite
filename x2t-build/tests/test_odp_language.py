#!/usr/bin/env python3
"""ODP -> PPTX and ODP -> Editor.bin -> PPTX preserve the slide deck language.

Usage: test_odp_language.py X2T_DIR [WORK_DIR]
"""
import sys
import tempfile
import zipfile
from pathlib import Path

from lxml import etree

from test_body_placeholder import A, P, convert, save_through_bin

BLANK = Path(__file__).resolve().parents[2] / "src-tauri/templates/blank.odp"
STYLE = "urn:oasis:names:tc:opendocument:xmlns:style:1.0"
FO = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
RUNS = [("Title", "de-DE"), ("Subtitle", "es-MX")]
NS = {"p": P, "a": A}


def fixture(path, language, country, script, disabled=()):
    """Use different languages for the default, title and subtitle."""
    with zipfile.ZipFile(BLANK) as src, zipfile.ZipFile(path, "w") as dst:
        for entry in src.infolist():
            data = src.read(entry)
            if entry.filename == "styles.xml":
                root = etree.fromstring(data)
                props, = root.xpath(
                    "//style:default-style[@style:family='graphic']/style:text-properties",
                    namespaces={"style": STYLE})
                for key in ("language", "country"):
                    props.attrib.pop(f"{{{FO}}}{key}", None)
                    for suffix in ("asian", "complex"):
                        props.attrib.pop(f"{{{STYLE}}}{key}-{suffix}", None)
                for slot in disabled:
                    key = f"{{{STYLE}}}language-{slot}" if slot else f"{{{FO}}}language"
                    props.set(key, "none")
                for key, value in (("language", language), ("country", country)):
                    if value is not None:
                        if script:
                            props.set(f"{{{STYLE}}}{key}-{script}", value)
                        else:
                            props.set(f"{{{FO}}}{key}", value)
                data = etree.tostring(root, encoding="UTF-8", xml_declaration=True)
            elif entry.filename == "content.xml":
                root = etree.fromstring(data)
                title, subtitle = root.xpath("//style:text-properties[@fo:language]",
                                             namespaces={"style": STYLE, "fo": FO})
                for props, (_, tag) in zip((title, subtitle), RUNS):
                    lang, region = tag.split("-")
                    props.set(f"{{{FO}}}language", lang)
                    props.set(f"{{{FO}}}country", region)
                data = etree.tostring(root, encoding="UTF-8", xml_declaration=True)
            dst.writestr(entry, data)


def read_languages(path):
    with zipfile.ZipFile(path) as archive:
        deck = etree.fromstring(archive.read("ppt/presentation.xml"))
        slide = etree.fromstring(archive.read("ppt/slides/slide1.xml"))
    defaults = deck.xpath("./p:defaultTextStyle/a:defPPr/a:defRPr/@lang", namespaces=NS)
    runs = [(r.findtext("a:t", namespaces=NS), r.xpath("string(a:rPr/@lang)", namespaces=NS))
            for r in slide.findall(".//a:r", NS)]
    return defaults, runs


def export_odp(x2t, folder, tag, rtl):
    """Start with a presentation default, then use the real ODP exporter."""
    pptx = folder / "source.pptx"
    with zipfile.ZipFile(BLANK.with_suffix(".pptx")) as src, zipfile.ZipFile(pptx, "w") as dst:
        for entry in src.infolist():
            data = src.read(entry)
            if entry.filename == "ppt/presentation.xml":
                root = etree.fromstring(data)
                if rtl:
                    root.set("rtl", "1")
                default = etree.SubElement(root, f"{{{P}}}defaultTextStyle")
                paragraph = etree.SubElement(default, f"{{{A}}}defPPr")
                etree.SubElement(paragraph, f"{{{A}}}defRPr", lang=tag)
                data = etree.tostring(root, encoding="UTF-8", xml_declaration=True)
            elif entry.filename == "ppt/slides/slide1.xml":
                root = etree.fromstring(data)
                title, subtitle = root.findall(".//a:r/a:rPr", NS)
                title.set("lang", RUNS[0][1])
                subtitle.set("lang", RUNS[1][1])
                data = etree.tostring(root, encoding="UTF-8", xml_declaration=True)
            dst.writestr(entry, data)
    odp = folder / "export.odp"
    save_through_bin(x2t, str(pptx), str(odp), "export")
    return odp


def main():
    x2t = str(Path(sys.argv[1]).resolve())
    work = Path(sys.argv[2] if len(sys.argv) > 2 else tempfile.mkdtemp()).resolve()
    failed = 0
    for name, language, country, script, disabled, expected in [
        ("mixed", "fr", "FR", None, (), ["fr-FR"]),
        ("regional", "es", "MX", None, (), ["es-MX"]),
        ("complex", "ar", "SA", "complex", (), ["ar-SA"]),
        ("asian", "ja", "JP", "asian", (), ["ja-JP"]),
        ("fallback-asian", "ja", "JP", "asian", (None,), ["ja-JP"]),
        ("fallback-complex", "ar", "SA", "complex", (None,), ["ar-SA"]),
        ("fallback-both-disabled", "ar", "SA", "complex", (None, "asian"), ["ar-SA"]),
        ("absent", None, None, None, (), []),
        ("disabled", "none", "none", None, (), []),
    ]:
        folder = work / name
        folder.mkdir(parents=True, exist_ok=True)
        odp = folder / "sample.odp"
        fixture(odp, language, country, script, disabled)
        for route in ("direct", "editor"):
            result = folder / (route + ".pptx")
            if route == "direct":
                convert(x2t, str(odp), str(result))
            else:
                save_through_bin(x2t, str(odp), str(result), "open")
            defaults, runs = read_languages(result)
            ok = defaults == expected and runs == RUNS
            failed += not ok
            print(f"{name} {route}: {'ok' if ok else 'FAIL'} default={defaults}, text={runs}")
    for tag, rtl in [("fr-FR", False), ("ar-SA", True)]:
        folder = work / ("export-" + tag)
        folder.mkdir(parents=True, exist_ok=True)
        odp = export_odp(x2t, folder, tag, rtl)
        result = folder / "reopened.pptx"
        save_through_bin(x2t, str(odp), str(result), "reopen")
        defaults, runs = read_languages(result)
        with zipfile.ZipFile(result) as archive:
            deck = etree.fromstring(archive.read("ppt/presentation.xml"))
        is_rtl = deck.get("rtl") in ("1", "true")
        ok = defaults == [tag] and runs == RUNS and is_rtl == rtl
        failed += not ok
        print(f"export {tag}: {'ok' if ok else 'FAIL'} default={defaults}, rtl={is_rtl}, text={runs}")
    return int(failed != 0)


if __name__ == "__main__":
    sys.exit(main())
