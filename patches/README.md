# Submodule patches

Changes carried on top of the `src/web-apps` and `src/sdkjs` submodules until
the submodule revision includes them. `scripts/apply-patches.mjs` applies each
folder as one series, in file-name order:

- `build-frontend-prod.mjs` (release frontend) and `prepare-dist.sh` /
  `prepare-dist.ps1` (development builds) apply them before building or copying
  and take them back afterwards, so the submodules end as they started.
- `compile-doctrenderer-sdkjs.sh` applies `doctrenderer-sdkjs/` to the sdkjs tag
  it checks out for x2t.
- For `tauri dev`, apply them once by hand and take them back before updating a
  submodule:

```
node scripts/apply-patches.mjs apply
node scripts/apply-patches.mjs status
node scripts/apply-patches.mjs revert
```

A build stops when a series no longer applies. After a submodule update that
usually means upstream already has the change: remove that patch from here.

## Origin

| Patch | Origin |
| --- | --- |
| `web-apps/0001-onlyoffice-61a71b365.patch` | ONLYOFFICE/web-apps `61a71b3659a1a35a641fc9ffe3c7c0df8b3e6878` |
| `web-apps/0002-onlyoffice-6c82f398f.patch` | ONLYOFFICE/web-apps `6c82f398fcc92c70591177011ab538d8b0695484` |
| `web-apps/0003-onlyoffice-caf566bf3.patch` | ONLYOFFICE/web-apps `caf566bf37180d9d947a5d773f651b5b26609feb` |
| `web-apps/0004-onlyoffice-4bb7a73f6.patch` | ONLYOFFICE/web-apps `4bb7a73f652a83f6424fc77caa957f3a07ae108a` |
| `web-apps/0005-onlyoffice-c34647af7.patch` | ONLYOFFICE/web-apps `c34647af7fcf92e90deab92d59993c2d3ca61e1a` (applies after 0004) |
| `web-apps/0006-pdfeditor-es-redact-censurar.patch` | own |
| `web-apps/0007-spreadsheet-cell-styles-edit.patch` | own, needs `sdkjs/0004-cell-styles-edit.patch` |
| `web-apps/0008-remove-smart-picker.patch` | own, removes the Nextcloud Smart Picker button and "Ask Nextcloud Assistant" menu entry in the three editors |
| `web-apps/0009-menu-search-before-first-show.patch` | own, a menu with type-ahead search ignores a letter key that reaches it before its first show |
| `web-apps/0010-spreadsheet-quick-print-all-visible-sheets.patch` | own, the spreadsheet quick print warning (`SSE.Controllers.Main.textTryQuickPrint`) says all visible sheets of the workbook will be printed, in the ten interface languages of `src/bridge.js` (en, es, fr, de, it, pt, ru, uk, zh, ja); the question after `<br>` is the one each locale already had |
| `web-apps/0011-spelling-no-dictionary-tip.patch` | own, the spell checking button says when the text is in a language without a dictionary; "Add dictionary…" calls `AddSpellCheckDictionary`, which `src/bridge.js` provides |
| `web-apps/0012-document-language-scope-note.patch` | own, the document language dialog says what the document language applies to |
| `web-apps/0013-desktop-save-as-format-panel.patch` | own, in the desktop app File > Save as opens the panel of formats of Download as, captioned Save as; the entry that opened the native dialog straight away is hidden. `src/editor-patches.js` trims the panel to the formats the bridge writes and opens it for Ctrl+Shift+S |
| `web-apps/0014-desktop-export-copy-panel.patch` | own, applies after 0013: in the desktop app Save Copy as (shown as Export by `src/editor-patches.js`) writes a copy in the format picked in its panel, PDF included; the spreadsheet editor's own Export to PDF entry is hidden |
| `web-apps/0015-desktop-save-as-no-compatibility-question.patch` | own, in the desktop app saving as DOCX, DOCM or DOTX from the panel of formats asks nothing about compatibility: the bridge saves with `asc_nativeGetFile`, which does not take that choice |
| `web-apps/0016-euro-office-5213dab1a.patch` | Euro-Office/web-apps `5213dab1a83807499f6e02afb251cf4967f0e349` (PR #321) |
| `web-apps/0017-euro-office-c2642e733.patch` | Euro-Office/web-apps `c2642e733` (PR #422), paragraph spacing in points |
| `web-apps/0018-paragraph-line-spacing-in-points.patch` | own, extends the spacing preference to exact and minimum line spacing |
| `web-apps/0019-proofing-language-order.patch` | own, sorts proofing languages by native name |
| `web-apps/0020-blank-sheet-proofing-language.patch` | own, uses the proofing language of a new spreadsheet without replacing a saved dictionary choice |
| `web-apps/0021-apply-proofing-language-dialog.patch` | own, allows replacing language assignments in the document language dialog |
| `web-apps/0022-euro-office-318563a94e.patch` | Euro-Office/web-apps `318563a94e` |
| `web-apps/0023-layout-indent-units.patch` | own, reads Layout indents from paragraph measurements at startup and when switching units |
| `web-apps/0024-paragraph-panel-indent-units.patch` | own, refreshes indents in the paragraph panel from the selection when switching ruler units |
| `sdkjs/0001-document-custom-functions-follow-macros.patch` | own |
| `sdkjs/0002-speech-text-as-plain-text.patch` | own |
| `sdkjs/0003-pdf-no-document-javascript.patch` | own |
| `sdkjs/0004-cell-styles-edit.patch` | own |
| `sdkjs/0005-toc-page-number-format.patch` | own |
| `sdkjs/0006-styleref-number-only.patch` | own |
| `sdkjs/0007-caption-chapter-restart.patch` | own |
| `sdkjs/0008-ods-column-without-style-default-width.patch` | own, reads the `eoOdfSource` mark `src/bridge.js` sets on the editor |
| `sdkjs/0009-image-align-page-in-cell.patch` | own, a floating image aligned to the page (`wp:align` with `relativeFrom="page"`) and laid out in a table cell aligns to the cell's limits, from the same origin as an offset |
| `sdkjs/0010-page-break-drag-fits-page.patch` | own, a page break dragged in the page break preview moves as in Excel: the print scale goes down when the page before it no longer fits the paper, and a break dropped on an edge of the printed range is removed instead of written there. The page and its printed range are the ones under the pointer, and a page that fits at no scale leaves the scale as it is |
| `sdkjs/0011-moved-page-break-keeps-pt.patch` | own, a page break that is moved keeps its `pt`: empty for a manual one, which without it was saved with `pt="1"`, as made by a pivot table, and set for one a pivot table made. Undo puts a break back with the printed range, `man` and `pt` it had |
| `sdkjs/0012-page-break-of-its-printed-range.patch` | own, applies after 0011: a page break is found by its index and by the printed range it is for, so moving, removing, undoing or redoing a break leaves alone a break with the same index of another printed range |
| `sdkjs/0013-sheet-undo-after-save-keeps-modified.patch` | own, a sheet that is saved, undone and edited again has changes: the new edit drops the point the user saved, and History no longer takes the new point for it, nor does a save that fails afterwards. The recovery session gets the same batches |
| `sdkjs/0014-document-undo-after-save-keeps-modified.patch` | own, the change of 0013 in the History of the document and presentation editors (`word/Editor/History.js`). Their autosave skips a document that says it has no changes, so the new edit now reaches the recovery session too |
| `sdkjs/0015-refused-save-is-not-a-user-save.patch` | own, a save the desktop editor refuses (a long action, a group of actions or a transaction under way) is no longer left marked as the user's in the three editors (`asc_Save` of `cell/Local/api.js`, `slide/Local/api.js`, `word/Local/api.js`). The next call the autosave or `src/editor-patches.js` made to send the changes to the recovery session took it for the user's save and wrote the file |
| `sdkjs/0016-review-view-puts-back-user-saved-point.patch` | own, applies after 0014: the Final and Original views of the review set the points after the current one aside and show the document in a point of their own, which drops the point of the user's save when it is one of them. It is kept with the points set aside and put back with them |
| `sdkjs/0017-document-save-refused-in-review-view.patch` | own, the desktop document editor refuses a save by the checks of the web one (`_saveLocalCheck` of `word/Local/api.js` is `_saveCheck`, as in the presentation editor): no Ctrl+S, Save as or Export, and no batch for the recovery session, inside the Final and Original views of the review, in a group of actions or with the editor of a chart open. A save inside a view wrote the view, with every tracked change accepted or rejected, and marked as saved a point that is undone when the view is left |
| `sdkjs/0018-page-break-drag-turns-fit-to-into-scale.patch` | own, applies after 0012: a page break dragged in the page break preview moves too in a sheet fitted to a number of pages ("fit to", `fitToWidth` and `fitToHeight`). "Fit to" leaves out the manual breaks of the fitted direction and computes the scale, so a drag that writes a break of that direction, or whose page needs a lower scale, first turns "fit to" into a set scale, the one in use (`fitToWidthHeight(0, 0, scale)`, the call of the scale entry of the layout tab), in the same history point; any other drag leaves "fit to" as it is. Undo and redo of `fitToPage` tell the pages and the layout tab again: after an undo that put "fit to" back the tab showed it off. The point keeps the scale in use though it does not change (a `Layout_Scale` item written after the ones of "fit to"): once undo has put "fit to" back it computes its scale again, another one at another zoom, and redo sets the one of the drag. A drag that would change nothing opens no history point, so what was undone before it can still be redone: a break dropped past the last edge of a fitted direction whose page fits at no scale, as one dropped on its first edge. A corner of a page, where two breaks cross, is no break to drag (`_hitPageBreak`): it was taken for a row break of the far corner. A break that is not the one the page under the pointer ends at (the first side of a page, with the page before it scrolled out of view) is not moved |
| `sdkjs/0019-review-view-sends-pending-changes-to-recovery.patch` | own, applies after 0016 and 0017: before the Final or Original view of the review makes its point, the desktop document editor sends the recovery session the changes it has not got yet, as the autosave does (`BeginViewModeInReview` wrapped in `word/Local/api.js`). The point of the view moved `SavedIndex` of History down to it while 0017 refuses every batch in the view: an edit made just before the view did not reach the recovery session while it was shown, and an undo made just before it was never sent after it was left. `SavedIndex` is also set aside with the points after the current one and put back with them (`SaveRedoPoints`, `PopRedoPoints`) |
| `sdkjs/0020-pasted-table-headers.patch` | own, pasting into a table updates the names of the columns written across all destinations. A formula pasted into a header supplies its calculated text. Reopening the sheet and exporting to PDF both use the table names |
| `sdkjs/0021-explicit-table-header-count.patch` | own, structured references exclude the header from the data when a table explicitly declares one header row |
| `doctrenderer-sdkjs/0001-skip-document-custom-functions-in-converter.patch` | own, against ONLYOFFICE/sdkjs `v10.0.0.169` (`3679e0375a758d7dc59d31337a45461be3525ed8`) |
| `doctrenderer-sdkjs/0002-print-options-bound-to-sheet.patch` | own, against ONLYOFFICE/sdkjs `v10.0.0.169`: a spreadsheet PDF asked for all sheets keeps each sheet's scale instead of fitting it to one page |
| `doctrenderer-sdkjs/0003-image-align-page-in-cell.patch` | own, against ONLYOFFICE/sdkjs `v10.0.0.169`: the change of `sdkjs/0009-image-align-page-in-cell.patch` for the PDF that x2t writes |
