## ODF round trip, 19 files

### fidelity.docx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| sections **≠** | 2 | 3 |
| landscape sections **≠** | 2 | 1 |
| sections in detail **≠** | landscape top=720 bottom=720 headers=0 footers=0<br>landscape top=720 bottom=720 headers=0 footers=0 | portrait top=1440 bottom=1440 headers=1 footers=1<br>portrait top=1440 bottom=1440 headers=0 footers=0<br>landscape top=1440 bottom=1440 headers=1 footers=1 |
| header texts **≠** | (none) | Fidelity header text |
| footer texts **≠** | (none) | Fidelity footer page  |
| PAGE fields in footers **≠** | 0 | 4 |
| ODT: master pages with header/footer **≠** | 0 of 3 | 2 of 3 |
| ODT: footer texts, [field] **≠** | (none) | Fidelity footer page [1] |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### fidelity.pptx

ODF cycle, what the fixes are about: none.

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### fidelity.xlsx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| number formats **≠** | #,##0.00"  €"×5<br>#,##0.00×5<br>0%×6<br>yyyy-mm-dd×5 | #,##0.00"  €"×5<br>#,##0.00×5<br>0%×1<br>0.0%×5<br>yyyy-mm-dd×5 |
| values as in the OOXML cycle | yes | yes |
| ODS: time values | (none) | (none) |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### numfmt-lo.ods

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| number formats **≠** | #,##0.00 [$]×1<br>#,##0.00"   €"×1<br>#,##0.00×1<br>0%×2<br>0.00%×1<br>0.00000×1<br>[$] #,##0.00×1<br>hh:mm:ss×1<br>yyyy-mm-dd×1 | #,##0.00 [$€]×1<br>#,##0.00"   €"×1<br>#,##0.00×1<br>0%×1<br>0.0%×1<br>0.00%×1<br>0.00000×1<br>0.00×1<br>[$$] #,##0.00×1<br>hh:mm:ss×1<br>yyyy-mm-dd×1 |
| values as in the OOXML cycle | yes | yes |
| ODS: time values | PT12H00M00S | PT12H00M00S |

ODF cycle, other features that differ between the builds:

| feature | official | own |
|---|---|---|
| cells with a number format **≠** | 10 | 11 |

OOXML cycle, features that differ between the builds:

| feature | official | own |
|---|---|---|
| number formats **≠** | # ?/?×1<br>#,##0.00 [$€]×1<br>#,##0.00" €"×1<br>#,##0.00×1<br>0%×2<br>0.00%×1<br>0.00E+00×1<br>[$$]#,##0.00×1<br>hh:mm:ss×1<br>yyyy-mm-dd×1 | # ?/?×1<br>#,##0.00 [$€]×1<br>#,##0.00" €"×1<br>#,##0.00×1<br>0%×1<br>0.0%×1<br>0.00%×1<br>0.00E+00×1<br>0.00×1<br>[$$]#,##0.00×1<br>hh:mm:ss×1<br>yyyy-mm-dd×1 |
| cells with a number format **≠** | 11 | 12 |

### numfmt.xlsx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| number formats **≠** | #,##0.00 [$]×1<br>#,##0.00"  €"×1<br>#,##0.00×1<br>0%×2<br>0.00%×1<br>0.00000×1<br>0.00×1<br>[$] #,##0.00×1<br>hh:mm:ss×1<br>yyyy-mm-dd×1 | #,##0.00 [$€]×1<br>#,##0.00"  €"×1<br>#,##0.00×1<br>0%×1<br>0.0%×1<br>0.00%×1<br>0.00000×1<br>0.00×1<br>[$$] #,##0.00×1<br>hh:mm:ss×1<br>yyyy-mm-dd×1 |
| values as in the OOXML cycle | yes | yes |
| ODS: time values | PT12H00M00S | PT12H00M00S |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### page-begin-instr-sepresult-end.docx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| sections | 1 | 1 |
| landscape sections | 0 | 0 |
| sections in detail | portrait top=720 bottom=1440 headers=0 footers=1 | portrait top=720 bottom=1440 headers=0 footers=1 |
| header texts | (none) | (none) |
| footer texts **≠** | page 1 | page  |
| PAGE fields in footers | 2 | 2 |
| ODT: master pages with header/footer | 2 of 2 | 2 of 2 |
| ODT: footer texts, [field] **≠** | page 1[] | page [1] |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### page-field-word.docx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| sections | 1 | 1 |
| landscape sections | 0 | 0 |
| sections in detail | portrait top=1440 bottom=1440 headers=1 footers=1 | portrait top=1440 bottom=1440 headers=1 footers=1 |
| header texts | Single section header | Single section header |
| footer texts | page  | page  |
| PAGE fields in footers **≠** | 2 | 3 |
| ODT: master pages with header/footer **≠** | 1 of 2 | 2 of 2 |
| ODT: footer texts, [field] | page [1] | page [1] |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### page-fldsimple.docx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| sections | 1 | 1 |
| landscape sections | 0 | 0 |
| sections in detail | portrait top=720 bottom=1440 headers=0 footers=1 | portrait top=720 bottom=1440 headers=0 footers=1 |
| header texts | (none) | (none) |
| footer texts | page  | page  |
| PAGE fields in footers | 2 | 2 |
| ODT: master pages with header/footer | 2 of 2 | 2 of 2 |
| ODT: footer texts, [field] | page [1] | page [1] |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### page-head-result-end.docx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| sections | 1 | 1 |
| landscape sections | 0 | 0 |
| sections in detail | portrait top=720 bottom=1440 headers=0 footers=1 | portrait top=720 bottom=1440 headers=0 footers=1 |
| header texts | (none) | (none) |
| footer texts | page  | page  |
| PAGE fields in footers | 2 | 2 |
| ODT: master pages with header/footer | 2 of 2 | 2 of 2 |
| ODT: footer texts, [field] | page [1] | page [1] |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### page-head-resultend.docx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| sections | 1 | 1 |
| landscape sections | 0 | 0 |
| sections in detail | portrait top=720 bottom=1440 headers=0 footers=1 | portrait top=720 bottom=1440 headers=0 footers=1 |
| header texts | (none) | (none) |
| footer texts | page  | page  |
| PAGE fields in footers | 2 | 2 |
| ODT: master pages with header/footer | 2 of 2 | 2 of 2 |
| ODT: footer texts, [field] | page [1] | page [1] |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### page-onerun.docx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| sections | 1 | 1 |
| landscape sections | 0 | 0 |
| sections in detail | portrait top=720 bottom=1440 headers=0 footers=1 | portrait top=720 bottom=1440 headers=0 footers=1 |
| header texts | (none) | (none) |
| footer texts **≠** | page 1 | page  |
| PAGE fields in footers | 2 | 2 |
| ODT: master pages with header/footer | 2 of 2 | 2 of 2 |
| ODT: footer texts, [field] **≠** | page 1[] | page [1] |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### page-word5-noproof.docx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| sections | 1 | 1 |
| landscape sections | 0 | 0 |
| sections in detail | portrait top=720 bottom=1440 headers=0 footers=1 | portrait top=720 bottom=1440 headers=0 footers=1 |
| header texts | (none) | (none) |
| footer texts | page  | page  |
| PAGE fields in footers | 2 | 2 |
| ODT: master pages with header/footer | 2 of 2 | 2 of 2 |
| ODT: footer texts, [field] | page [1] | page [1] |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### page-word5.docx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| sections | 1 | 1 |
| landscape sections | 0 | 0 |
| sections in detail | portrait top=720 bottom=1440 headers=0 footers=1 | portrait top=720 bottom=1440 headers=0 footers=1 |
| header texts | (none) | (none) |
| footer texts | page  | page  |
| PAGE fields in footers | 2 | 2 |
| ODT: master pages with header/footer | 2 of 2 | 2 of 2 |
| ODT: footer texts, [field] | page [1] | page [1] |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### pct-lo.ods

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| number formats **≠** | 0%×2<br>0.00%×1 | 0%×1<br>0.0%×1<br>0.00%×1 |
| values as in the OOXML cycle | yes | yes |
| ODS: time values | (none) | (none) |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds:

| feature | official | own |
|---|---|---|
| number formats **≠** | 0%×2<br>0.00%×1 | 0%×1<br>0.0%×1<br>0.00%×1 |

### pct.xlsx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| number formats **≠** | 0%×2<br>0.00%×1 | 0%×1<br>0.0%×1<br>0.00%×1 |
| values as in the OOXML cycle | yes | yes |
| ODS: time values | (none) | (none) |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### two-sections-landscape.docx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| sections **≠** | 1 | 2 |
| landscape sections | 1 | 1 |
| sections in detail **≠** | landscape top=720 bottom=720 headers=0 footers=0 | portrait top=1440 bottom=1440 headers=1 footers=1<br>landscape top=1440 bottom=1440 headers=1 footers=1 |
| header texts **≠** | (none) | Header of section one |
| footer texts **≠** | (none) | Footer one page  |
| PAGE fields in footers **≠** | 0 | 4 |
| ODT: master pages with header/footer **≠** | 0 of 3 | 2 of 3 |
| ODT: footer texts, [field] **≠** | (none) | Footer one page [1] |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### two-sections-lo.odt

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| sections **≠** | 1 | 2 |
| landscape sections | 1 | 1 |
| sections in detail **≠** | landscape top=1440 bottom=1440 headers=1 footers=1 | portrait top=1440 bottom=1440 headers=1 footers=1<br>landscape top=1440 bottom=1440 headers=1 footers=1 |
| header texts | Header of section one | Header of section one |
| footer texts | Footer one page  | Footer one page  |
| PAGE fields in footers **≠** | 2 | 4 |
| ODT: master pages with header/footer **≠** | 1 of 3 | 3 of 3 |
| ODT: footer texts, [field] **≠** | Footer one page [2] | Footer one page [1]<br>Footer one page [2] |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### two-sections-own-header.docx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| sections **≠** | 1 | 2 |
| landscape sections | 1 | 1 |
| sections in detail **≠** | landscape top=1440 bottom=1440 headers=1 footers=1 | portrait top=1440 bottom=1440 headers=1 footers=1<br>landscape top=1440 bottom=1440 headers=1 footers=1 |
| header texts **≠** | Header of section two | Header of section one<br>Header of section two |
| footer texts **≠** | Footer of section two | Footer of section two<br>Footer one page  |
| PAGE fields in footers **≠** | 0 | 2 |
| ODT: master pages with header/footer **≠** | 1 of 3 | 3 of 3 |
| ODT: footer texts, [field] **≠** | Footer of section two | Footer of section two<br>Footer one page [1] |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

### two-sections-portrait.docx

ODF cycle, what the fixes are about:

| feature | official | own |
|---|---|---|
| sections **≠** | 1 | 2 |
| landscape sections | 0 | 0 |
| sections in detail **≠** | portrait top=720 bottom=720 headers=0 footers=0 | portrait top=1440 bottom=1440 headers=1 footers=1<br>portrait top=1440 bottom=1440 headers=1 footers=1 |
| header texts **≠** | (none) | Header of section one |
| footer texts **≠** | (none) | Footer one page  |
| PAGE fields in footers **≠** | 0 | 4 |
| ODT: master pages with header/footer **≠** | 0 of 3 | 2 of 3 |
| ODT: footer texts, [field] **≠** | (none) | Footer one page [1] |

ODF cycle, other features that differ between the builds: none.

OOXML cycle, features that differ between the builds: none.

