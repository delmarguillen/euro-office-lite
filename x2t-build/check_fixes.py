#!/usr/bin/env python3
"""Compares the ODF round trip of several x2t builds, feature by feature.

Each build has run tools/odf-fidelity/roundtrip.py on the same files. For each
file this prints, per build, what its ODF cycle kept (the final OOXML file and
the first ODF file), then every other feature that differs between the builds,
in the ODF cycle and in the OOXML cycle. A build that fixes something shows up
in the first table; a build that breaks something shows up in the others.

Usage: check_fixes.py LABEL=RT_DIR [LABEL=RT_DIR...] -- NAME...
Needs lxml, openpyxl and python-pptx. Writes Markdown to stdout.
"""
import os
import sys
import zipfile

from lxml import etree

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "tools", "odf-fidelity"))
from features import NS, W, features  # noqa: E402

TEXT = "urn:oasis:names:tc:opendocument:xmlns:text:1.0"
STYLE = "urn:oasis:names:tc:opendocument:xmlns:style:1.0"
OOXML = {"docx": "docx", "odt": "docx", "xlsx": "xlsx", "ods": "xlsx", "pptx": "pptx", "odp": "pptx"}
ODF = {"docx": "odt", "xlsx": "ods", "pptx": "odp"}

KEY = {
    "docx": ["sections", "landscape sections", "sections in detail", "_header texts", "_footer texts",
             "PAGE fields in footers", "ODT: master pages with header/footer", "ODT: footer texts, [field]"],
    "xlsx": ["_number formats", "values as in the OOXML cycle", "ODS: time values"],
    "pptx": [],
}


def docx_sections(path):
    """One entry per section: orientation, top and bottom margin, header and footer references."""
    body = etree.fromstring(zipfile.ZipFile(path).read("word/document.xml")).find("w:body", NS)
    out = []
    for sect in body.findall(".//w:sectPr", NS):
        size, margin = sect.find("w:pgSz", NS), sect.find("w:pgMar", NS)
        orient = "landscape" if size is not None and size.get(W + "orient") == "landscape" else "portrait"
        top = margin.get(W + "top") if margin is not None else "-"
        bottom = margin.get(W + "bottom") if margin is not None else "-"
        out.append(f"{orient} top={top} bottom={bottom} headers={len(sect.findall('w:headerReference', NS))} "
                   f"footers={len(sect.findall('w:footerReference', NS))}")
    return out


def marked_text(element):
    """The text of an element, with the content of page number fields in square brackets."""
    field = element.tag in ("{%s}page-number" % TEXT, "{%s}page-count" % TEXT)
    inner = (element.text or "") + "".join(marked_text(child) + (child.tail or "") for child in element)
    return f"[{inner}]" if field else inner


def odt_extra(path):
    z = zipfile.ZipFile(path)
    styles = etree.fromstring(z.read("styles.xml"))
    masters = styles.findall(".//{%s}master-page" % STYLE)
    with_both = sum(1 for m in masters if m.find("{%s}header" % STYLE) is not None
                    or m.find("{%s}footer" % STYLE) is not None)
    footers = sorted(set(marked_text(f) for f in styles.findall(".//{%s}footer" % STYLE)))
    return {"ODT: master pages with header/footer": f"{with_both} of {len(masters)}",
            "ODT: footer texts, [field]": [t for t in footers if t.strip()]}


def ods_extra(path):
    content = etree.fromstring(zipfile.ZipFile(path).read("content.xml"))
    office = "urn:oasis:names:tc:opendocument:xmlns:office:1.0"
    return {"ODS: time values": sorted(c.get("{%s}time-value" % office) for c in content.iter()
                                       if c.get("{%s}time-value" % office))}


def collect(rt, name):
    """Features of the ODF cycle and of the OOXML cycle of one file in one round-trip folder."""
    ext = name.rsplit(".", 1)[1]
    ooxml = OOXML[ext]
    base = os.path.join(rt, name)
    odf = features(os.path.join(base, "odf", "o2", f"final.{ooxml}"))
    plain = features(os.path.join(base, "ooxml", "o2", f"final.{ooxml}"))
    first_odf = os.path.join(base, "odf", f"s1.{ODF[ooxml]}")
    if ooxml == "docx":
        odf["sections in detail"] = docx_sections(os.path.join(base, "odf", "o2", "final.docx"))
        plain["sections in detail"] = docx_sections(os.path.join(base, "ooxml", "o2", "final.docx"))
        odf.update(odt_extra(first_odf))
    if ooxml == "xlsx":
        odf["values as in the OOXML cycle"] = "yes" if odf["_values"] == plain["_values"] else "no"
        odf.update(ods_extra(first_odf))
    return odf, plain


def cell(value):
    if isinstance(value, list):
        value = "<br>".join(str(v) for v in value) if value else "(none)"
    return str(value).replace("|", "\\|").replace("\n", " ")


def table(title, labels, rows):
    if not rows:
        print(f"{title}: none.\n")
        return
    print(f"{title}:\n")
    print("| feature | " + " | ".join(labels) + " |")
    print("|---|" + "---|" * len(labels))
    for key, values in rows:
        mark = "" if all(v == values[0] for v in values) else " **≠**"
        print(f"| {key.lstrip('_')}{mark} | " + " | ".join(cell(v) for v in values) + " |")
    print()


def main():
    split = sys.argv.index("--")
    builds = [arg.split("=", 1) for arg in sys.argv[1:split]]
    labels = [b[0] for b in builds]
    for name in sys.argv[split + 1:]:
        got = [collect(rt, name) for _, rt in builds]
        kind = OOXML[name.rsplit(".", 1)[1]]
        print(f"### {name}\n")
        keys = [k for k in KEY[kind] if k in got[0][0]]
        table("ODF cycle, what the fixes are about", labels, [(k, [g[0].get(k, "—") for g in got]) for k in keys])
        rest = [k for k in got[0][0] if k not in keys]
        table("ODF cycle, other features that differ between the builds", labels,
              [(k, [g[0].get(k, "—") for g in got]) for k in rest
               if any(g[0].get(k) != got[0][0].get(k) for g in got)])
        table("OOXML cycle, features that differ between the builds", labels,
              [(k, [g[1].get(k, "—") for g in got]) for k in got[0][1]
               if any(g[1].get(k) != got[0][1].get(k) for g in got)])


if __name__ == "__main__":
    main()
