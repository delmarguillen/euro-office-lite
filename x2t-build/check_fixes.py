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
FO = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
OOXML = {"docx": "docx", "odt": "docx", "xlsx": "xlsx", "ods": "xlsx", "pptx": "pptx", "odp": "pptx"}
ODF = {"docx": "odt", "xlsx": "ods", "pptx": "odp"}

KEY = {
    "docx": ["sections", "landscape sections", "sections in detail", "_header texts", "_footer texts",
             "PAGE fields in footers", "ODT: master pages with header/footer", "ODT: footer texts, [field]",
             "sections, type and paper", "ODT: pages"],
    "xlsx": ["_number formats", "_number formats by cell", "values as in the OOXML cycle", "ODS: time values"],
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


def has_continuous_break(path):
    """Whether a source DOCX has a section that starts at a continuous break."""
    if not path.endswith(".docx"):
        return False
    body = etree.fromstring(zipfile.ZipFile(path).read("word/document.xml")).find("w:body", NS)
    return any(t.get(W + "val") == "continuous" for t in body.iterfind(".//w:sectPr/w:type", NS))


def docx_section_types(path):
    """One entry per section: how it starts and its paper size, in twips."""
    body = etree.fromstring(zipfile.ZipFile(path).read("word/document.xml")).find("w:body", NS)
    out = []
    for sect in body.findall(".//w:sectPr", NS):
        kind, size = sect.find("w:type", NS), sect.find("w:pgSz", NS)
        start = kind.get(W + "val") if kind is not None else "nextPage"
        paper = f"{size.get(W + 'w')}x{size.get(W + 'h')}" if size is not None else "-"
        out.append(f"{start} {paper}")
    return out


def odt_style_map(*roots):
    """Paragraph styles by name, from the automatic and the common styles."""
    found = {}
    for root in roots:
        for s in root.iter("{%s}style" % STYLE):
            if s.get("{%s}family" % STYLE) == "paragraph":
                found[s.get("{%s}name" % STYLE)] = s
    return found


def page_start(paragraph, paragraph_styles):
    """(master page it names, whether it has a page break before it), following the parent styles."""
    name = paragraph.get("{%s}style-name" % TEXT)
    master, page_break = None, False
    while name in paragraph_styles:
        s = paragraph_styles[name]
        master = master or s.get("{%s}master-page-name" % STYLE) or None
        props = s.find("{%s}paragraph-properties" % STYLE)
        page_break = page_break or (props is not None and props.get("{%s}break-before" % FO) == "page")
        name = s.get("{%s}parent-style-name" % STYLE)
    return master, page_break


def page_layouts(styles):
    """The page of each master page: paper size, top and bottom margin."""
    layouts = {}
    for layout in styles.iter("{%s}page-layout" % STYLE):
        p = layout.find("{%s}page-layout-properties" % STYLE)
        layouts[layout.get("{%s}name" % STYLE)] = (
            f"{p.get('{%s}page-width' % FO)}x{p.get('{%s}page-height' % FO)}, "
            f"top {p.get('{%s}margin-top' % FO)}, bottom {p.get('{%s}margin-bottom' % FO)}")
    return {m.get("{%s}name" % STYLE): layouts.get(m.get("{%s}page-layout-name" % STYLE), "-")
            for m in styles.iter("{%s}master-page" % STYLE)}


def odt_pages(path):
    """Each paragraph that starts a page in the ODT: the first one, one that names a master page and one
    with a page break before it; with the page it is on."""
    z = zipfile.ZipFile(path)
    content = etree.fromstring(z.read("content.xml"))
    styles = etree.fromstring(z.read("styles.xml"))
    paragraph_styles = odt_style_map(styles, content)
    masters = page_layouts(styles)
    out, current = [], None
    for p in content.iter("{%s}p" % TEXT, "{%s}h" % TEXT):
        master, page_break = page_start(p, paragraph_styles)
        text = "".join(p.itertext()).strip() or "(empty)"
        if current is None:
            current = master or "Standard"
            out.append(f"{text}: first page, {masters.get(current, '-')}")
        elif master:
            current = master
            how = "page break and master page" if page_break else "master page"
            out.append(f"{text}: {how}, {masters.get(current, '-')}")
        elif page_break:
            out.append(f"{text}: page break, {masters.get(current, '-')}")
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
        if has_continuous_break(os.path.join(base, name)):
            odf["sections, type and paper"] = docx_section_types(os.path.join(base, "odf", "o2", "final.docx"))
            plain["sections, type and paper"] = docx_section_types(os.path.join(base, "ooxml", "o2", "final.docx"))
            odf["ODT: pages"] = odt_pages(first_odf)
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
