# One-section documents whose footer holds a PAGE field, one per way of splitting the field into runs.
# Usage: python3 gen_page_fields.py OUT_DIR
import os, sys
from docx import Document
from docx.oxml import parse_xml
from docx.oxml.ns import nsdecls
W = nsdecls("w")
def r(inner): return f"<w:r {W}>{inner}</w:r>"
B, S_, E_ = '<w:fldChar w:fldCharType="begin"/>', '<w:fldChar w:fldCharType="separate"/>', '<w:fldChar w:fldCharType="end"/>'
I = '<w:instrText xml:space="preserve"> PAGE </w:instrText>'
T = "<w:t>1</w:t>"
NP = "<w:rPr><w:noProof/></w:rPr>"
VARIANTS = {
    "word5": [r(B), r(I), r(S_), r(T), r(E_)],                       # each piece in its own run
    "word5-noproof": [r(B), r(I), r(S_), r(NP + T), r(E_)],            # as Word: noProof on the result run
    "onerun": [r(B + I + S_ + T + E_)],                                # gen_fixtures.py form
    "head-result-end": [r(B + I + S_), r(T), r(E_)],                   # result in its own run, markers grouped
    "head-resultend": [r(B + I + S_), r(T + E_)],
    "begin-instr-sepresult-end": [r(B), r(I), r(S_ + T), r(E_)],
    "fldsimple": [f'<w:fldSimple {W} w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple>'],
}
out = sys.argv[1]
os.makedirs(out, exist_ok=True)
for name, pieces in VARIANTS.items():
    doc = Document()
    fp = doc.sections[0].footer.paragraphs[0]
    fp.add_run("page ")
    for x in pieces:
        fp._p.append(parse_xml(x))
    doc.add_paragraph("Body")
    doc.save(os.path.join(out, f"page-{name}.docx"))
