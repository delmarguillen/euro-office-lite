# Prints, per document, each feature in: the source, the first OOXML save,
# the OOXML cycle's final file and the ODF cycle's final file.
# Usage: python3 compare.py RT_DIR NAME... [--detail]
import json
import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from features import features

rt = sys.argv[1]
detail = "--detail" in sys.argv
names = [n for n in sys.argv[2:] if not n.startswith("--")]
out = {}
for name in names:
    base = os.path.join(rt, name)
    ext = {"odt": "docx", "ods": "xlsx", "odp": "pptx"}.get(name.rsplit(".", 1)[1], name.rsplit(".", 1)[1])
    cols = {
        "source": os.path.join(base, name) if name.endswith(ext) else None,
        "first save": os.path.join(base, "o0", f"first.{ext}"),
        "OOXML x2": os.path.join(base, "ooxml", "o2", f"final.{ext}"),
        "ODF x2": os.path.join(base, "odf", "o2", f"final.{ext}"),
    }
    got = {k: (features(v) if v else {}) for k, v in cols.items()}
    keys = list(got["first save"].keys())
    print(f"\n## {name}\n")
    print("| feature | source | first save | OOXML x2 | ODF x2 |")
    print("|---|---|---|---|---|")
    rows = {}
    for key in keys:
        vals = [got[c].get(key, "—") for c in cols]
        rows[key] = vals
        if key.startswith("_"):
            short = ["=" if v == vals[1] else f"≠ ({len(v) if isinstance(v, list) else v})" for v in vals]
            print(f"| {key[1:]} | {short[0]} | {len(vals[1]) if isinstance(vals[1], list) else vals[1]} items | {short[2]} | {short[3]} |")
            continue
        mark = "" if vals[2] == vals[3] else " **⚠**"
        print(f"| {key}{mark} | " + " | ".join(str(v) for v in vals) + " |")
    out[name] = rows
    for key in keys:
        if not key.startswith("_"):
            continue
        a, b, s = rows[key][2], rows[key][3], rows[key][1]
        if a != b or (detail and s != a):
            print(f"\n- {key[1:]}:")
            sa, sb = set(map(str, a)) if isinstance(a, list) else {str(a)}, set(map(str, b)) if isinstance(b, list) else {str(b)}
            print(f"  - only in OOXML x2: {sorted(sa - sb)}")
            print(f"  - only in ODF x2: {sorted(sb - sa)}")
            if detail:
                ss = set(map(str, s)) if isinstance(s, list) else {str(s)}
                print(f"  - first save but not OOXML x2: {sorted(ss - sa)}")
json.dump(out, open(os.path.join(rt, "features.json"), "w"), indent=1, default=str, ensure_ascii=False)
