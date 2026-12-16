#!/usr/bin/env python3
"""DOCX -> ODT -> DOCX: keep with next on paragraphs in a table, for each x2t given.

Not a test: it shows what each x2t does, to compare them. Up to -own4, x2t
writes w:keepNext of a paragraph in a table as nothing at all, also an explicit
off, while the paragraph style, converted before the body, is not in a table.
So a paragraph in a cell that turns off what its style turns on keeps it in
ODT. test_keep_with_next.py checks that case.

The fixture keep-in-table.docx (make_fixtures.py) has the paragraph style
Keep Next (w:keepNext), used by "Outside styled" and, with w:keepNext
w:val="0", by "Outside off"; then a table whose first cell has "Cell styled"
and "Cell off" the same way, "Cell direct" with w:keepNext and no style, and
"Cell plain"; then "End". Each x2t opens it the way of the app, through
Editor.bin, saves it as ODT, opens and saves that ODT again, and saves the
second one as DOCX.

For each paragraph and each file: what the paragraph sets itself, what its
paragraph style sets, and what it gets in the end, the first value found up
the style chain (on, off or - for nothing set). In ODT on is
fo:keep-with-next="always" and off is "auto".

Usage: repro_keep_in_table.py NAME=X2T_DIR [NAME=X2T_DIR ...] WORK_DIR
Needs lxml.
"""
import os
import sys
import zipfile

from lxml import etree

from test_keep_with_next import FIXTURES, FO, OFFICE, STYLE, TEXT, W, save_through_bin

FIXTURE = "keep-in-table.docx"
VALUE = {"always": "on", "auto": "off", None: "-"}


def odt_rows(odt):
    """[(text, in a table, own, style name, style value, effective)] of the paragraphs of ODT."""
    package = zipfile.ZipFile(odt)
    content = etree.fromstring(package.read("content.xml"))
    styles, named = {}, set()
    for root in (etree.fromstring(package.read("styles.xml")), content):
        for style in root.iter("{%s}style" % STYLE):
            if style.get("{%s}family" % STYLE) == "paragraph":
                styles[style.get("{%s}name" % STYLE)] = style
                if style.getparent().tag == "{%s}styles" % OFFICE:
                    named.add(style.get("{%s}name" % STYLE))

    def own(style):
        properties = style.find("{%s}paragraph-properties" % STYLE) if style is not None else None
        return properties.get("{%s}keep-with-next" % FO) if properties is not None else None

    rows = []
    for p in content.find(".//{%s}text" % OFFICE).iter("{%s}p" % TEXT, "{%s}h" % TEXT):
        name = p.get("{%s}style-name" % TEXT)
        chain = []
        while name in styles and name not in chain:
            chain.append(name)
            name = styles[name].get("{%s}parent-style-name" % STYLE)
        auto = [n for n in chain if n not in named]
        common = [n for n in chain if n in named]
        style = styles[common[0]] if common else None
        effective = next((own(styles[n]) for n in chain if own(styles[n]) is not None), None)
        in_table = any(a.tag == "{urn:oasis:names:tc:opendocument:xmlns:table:1.0}table-cell" for a in p.iterancestors())
        rows.append(("".join(p.itertext()), in_table,
                     VALUE[own(styles[auto[0]]) if auto else None],
                     (style.get("{%s}display-name" % STYLE) or common[0]) if style is not None else "-",
                     VALUE[own(style)], VALUE[effective]))
    return rows


def docx_rows(docx):
    """[(text, in a table, own, style name, style value, effective)] of the paragraphs of DOCX."""
    package = zipfile.ZipFile(docx)
    styles = {s.get("{%s}styleId" % W): s for s in etree.fromstring(package.read("word/styles.xml")).iter("{%s}style" % W)}

    def own(ppr):
        element = ppr.find("{%s}keepNext" % W) if ppr is not None else None
        if element is None:
            return None
        return "off" if element.get("{%s}val" % W, "true") in ("0", "false", "off") else "on"

    def link(element, tag):
        found = element.find("{%s}%s" % (W, tag)) if element is not None else None
        return found.get("{%s}val" % W) if found is not None else None

    rows = []
    body = etree.fromstring(package.read("word/document.xml")).find("{%s}body" % W)
    for p in body.iter("{%s}p" % W):
        ppr = p.find("{%s}pPr" % W)
        style_id = link(ppr, "pStyle")
        style = styles.get(style_id)
        effective, current, seen = own(ppr), style_id, set()
        while effective is None and current in styles and current not in seen:
            seen.add(current)
            effective = own(styles[current].find("{%s}pPr" % W))
            current = link(styles[current], "basedOn")
        name = link(style, "name") if style is not None else "-"
        rows.append(("".join(t.text or "" for t in p.iter("{%s}t" % W)), any(a.tag == "{%s}tc" % W for a in p.iterancestors()),
                     own(ppr) or "-", name, (own(style.find("{%s}pPr" % W)) or "-") if style is not None else "-",
                     effective or "-"))
    return rows


def main():
    if len(sys.argv) < 3 or "=" not in sys.argv[1]:
        sys.exit(__doc__)
    work = os.path.abspath(sys.argv[-1])
    src = os.path.join(FIXTURES, FIXTURE)
    print(f"## {FIXTURE}\n")
    print("own / style / effective: what the paragraph sets, what its style sets, what it gets.\n")
    print("| paragraph | in a table | original DOCX |")
    print("|---|---|---|")
    for text, in_table, own, name, style, effective in docx_rows(src):
        print(f"| {text} | {'yes' if in_table else 'no'} | {own} / {name} {style} / **{effective}** |")
    for argument in sys.argv[1:-1]:
        label, x2t_dir = argument.split("=", 1)
        folder = os.path.join(work, label)
        first, second, final = (os.path.join(folder, f) for f in ("s1.odt", "s2.odt", "final.docx"))
        save_through_bin(os.path.abspath(x2t_dir), src, first, "open")
        save_through_bin(os.path.abspath(x2t_dir), first, second, "reopen")
        save_through_bin(os.path.abspath(x2t_dir), second, final, "final")
        print(f"\n### {label}\n")
        print("| paragraph | first ODT | second ODT | DOCX from the second ODT |")
        print("|---|---|---|---|")
        for a, b, c in zip(odt_rows(first), odt_rows(second), docx_rows(final)):
            cells = [f"{r[2]} / {r[3]} {r[4]} / **{r[5]}**" for r in (a, b, c)]
            texts = {a[0], b[0], c[0]}
            print(f"| {' or '.join(sorted(texts))} | {' | '.join(cells)} |")


if __name__ == "__main__":
    main()
