// Drive the actual desktop APIs. A change to the default must leave direct
// language formatting alone unless the user checks the additional option.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { installDesktopApp } from './sdkjs-desktop-test-harness.mjs';
import { openSlideEditor, openWordEditor } from './sdkjs-word-test-harness.mjs';

const root = process.argv[2];
const word = `
  addParagraph('Hola');
  addParagraph('Hello');
  recalculate();
  var paragraphs = doc.GetAllParagraphs();
  var model = doc;
`;
const slide = `
  var paragraphs = [];
  var model = presentation;
  // There is no thumbnail canvas in the headless editor.
  presentation.SendThemesThumbnails = function() {};
  presentation.DrawingDocument.UpdateThumbnailsAttack = function() {};
  for (var text of ['Hola', 'Hello']) {
    presentation.addNextSlide(0);
    var track = new AscFormat.NewShapeTrack('rect', 0, 0, AscFormat.GetDefaultTheme(), null, null, null, 0);
    track.track({}, 100, 100);
    var shape = track.getShape(false, AscTest.DrawingDocument, null);
    shape.setBDeleted(false);
    shape.setParent(presentation.GetCurrentSlide());
    shape.addToDrawingObjects();
    shape.setNvSpPr(new AscFormat.UniNvPr());
    shape.setTxBody(AscFormat.CreateTextBodyFromString(text, AscTest.DrawingDocument, shape));
    shape.recalculate();
    paragraphs.push(shape.getDocContent().Content[0]);
  }
`;

for (const kind of ['word', 'slide']) {
  const open = kind === 'word' ? openWordEditor : openSlideEditor;
  function setup() {
    const run = open(root, { desktop: true });
    installDesktopApp(run, kind);
    run((kind === 'word' ? word : slide) + `
      var runs = paragraphs.map(function(p) { return p.Content[0]; });
      runs[0].Set_Lang_Val(2058);
      runs[1].Set_Lang_Val(1033);
      runs[0].SetBold(true);
      function languages() { return runs.map(function(r) { return r.Pr.Lang.Val; }).join(','); }
      AscCommon.History.Clear();
      api.CheckChangedDocument();
    `);
    assert.equal(run('languages()'), '2058,1033');
    return run;
  }

  test(kind + ' changes only the default unless explicitly selected', () => {
    const run = setup();
    run('api.asc_setDefaultLanguage(1036)');
    assert.equal(run('api.asc_getDefaultLanguage()'), 1036);
    assert.equal(run('languages()'), '2058,1033');
    run('api.asc_setDefaultLanguage(1036, true)');
    assert.equal(run('languages()'), '1036,1036');
  });

  test(kind + ' changes both languages as one undoable edit', () => {
    const run = setup();
    const before = run('api.asc_getDefaultLanguage()');
    run('api.asc_setDefaultLanguage(1036, true)');
    assert.equal(run('languages()'), '1036,1036');
    assert.equal(run('runs[0].Pr.Bold'), true);
    assert.equal(run('api.asc_getDefaultLanguage()'), 1036);
    run('api.Undo()');
    assert.equal(run('languages()'), '2058,1033');
    assert.equal(run('api.asc_getDefaultLanguage()'), before);
    run('api.Redo()');
    assert.equal(run('languages()'), '1036,1036');
    assert.equal(run('api.asc_getDefaultLanguage()'), 1036);
  });

  test(kind + ' will not interrupt an active editing action', () => {
    const run = setup();
    run('model.StartAction(AscDFH.historydescription_Document_SetDefaultLanguage)');
    const index = run('model.History.Index');
    assert.equal(run('api.asc_setDefaultLanguage(1036, true)'), null);
    assert.equal(run('model.History.Index'), index);
    assert.equal(run('languages()'), '2058,1033');
    run('model.FinalizeAction()');
    assert.equal(run('api.asc_setDefaultLanguage(1036, true)'), true);
    assert.equal(run('languages()'), '1036,1036');
  });

  test(kind + ' repeating a language keeps undo and redo intact', () => {
    const run = setup();
    run('api.asc_setDefaultLanguage(1036, true)');
    const index = run('model.History.Index');
    assert.equal(run('api.asc_setDefaultLanguage(1036, true)'), true);
    assert.equal(run('model.History.Index'), index);
    run('api.Undo()');
    assert.equal(run('languages()'), '2058,1033');
    run('api.asc_setDefaultLanguage(api.asc_getDefaultLanguage())');
    assert.equal(run('model.History.Can_Redo()'), true);
    run('api.Redo()');
    assert.equal(run('languages()'), '1036,1036');
  });

  test(kind + ' a different run still changes when the paragraph and default match', () => {
    const run = setup();
    run('api.asc_setDefaultLanguage(1036, true)');
    run('model.StartAction(AscDFH.historydescription_Document_SetDefaultLanguage); runs[1].Set_Lang_Val(2058); model.FinalizeAction();');
    run('api.asc_setDefaultLanguage(1036, true)');
    assert.equal(run('languages()'), '1036,1036');
    run('api.Undo()');
    assert.equal(run('languages()'), '1036,2058');
  });

  for (const failure of ['second paragraph', 'after default']) {
    test(kind + ' rolls back a failure at ' + failure + ' without undoing an earlier edit', () => {
      const run = setup();
      run('api.asc_setDefaultLanguage(1031)');
      const index = run('model.History.Index');
      if (failure === 'second paragraph') {
        run("paragraphs[1].ApplyProofingLanguage = () => { throw new Error('interrupted'); }");
      } else {
        run(`
          var setDefault = model.SetDefaultLanguage;
          model.SetDefaultLanguage = function(lang) {
            setDefault.call(this, lang);
            throw new Error('interrupted');
          };
        `);
      }
      assert.equal(run('api.asc_setDefaultLanguage(1036, true)'), null);
      assert.equal(run('languages()'), '2058,1033');
      assert.equal(run('api.asc_getDefaultLanguage()'), 1031);
      assert.equal(run('model.History.Index'), index);
      assert.equal(run('model.History.Can_Redo()'), false);
      run('api.Undo()');
      assert.equal(run('api.asc_getDefaultLanguage()'), 1033);
    });
  }

  test(kind + ' keeps a pending redo and the saved point if applying a language fails', () => {
    const run = setup();
    run(`
      api.asc_setDefaultLanguage(1031);
      model.History.Reset_SavedIndex(true);
      api.Undo();
    `);
    const state = 'JSON.stringify([model.History.SavedIndex, model.History.UserSavedIndex, model.History.ForceSave, model.History.StoredData.length])';
    const before = run(state);
    assert.equal(run('model.History.Can_Redo()'), true);
    run("paragraphs[1].ApplyProofingLanguage = () => { throw new Error('interrupted'); }");
    assert.equal(run('api.asc_setDefaultLanguage(1036, true)'), null);
    assert.equal(run('languages()'), '2058,1033');
    assert.equal(run(state), before);
    assert.equal(run('model.History.Can_Redo()'), true);
    run('api.Redo()');
    assert.equal(run('api.asc_getDefaultLanguage()'), 1031);
    assert.equal(run('languages()'), '2058,1033');
  });

  test(kind + ' a successful replacement discards redo and leaves the history stack balanced', () => {
    const run = setup();
    run('api.asc_setDefaultLanguage(1031); api.Undo()');
    assert.equal(run('api.asc_setDefaultLanguage(1036, true)'), true);
    assert.equal(run('model.History.Can_Redo()'), false);
    assert.equal(run('model.History.StoredData.length'), 0);
  });

  test(kind + ' apply to all changes script overrides even when the regular language matches', () => {
    const run = setup();
    run(`
      api.asc_setDefaultLanguage(1036, true);
      model.StartAction(AscDFH.historydescription_Document_SetDefaultLanguage);
      runs[0].Set_Lang_Bidi(1025);
      runs[0].Set_Lang_EastAsia(1041);
      model.FinalizeAction();
      function scriptLanguages() {
        var lang = runs[0].Get_CompiledPr(false).Lang;
        var collector = Object.create(AscWord.CParagraphSpellCheckerCollector.prototype);
        collector.CurLcid = -1;
        collector.HandleLang(lang);
        collector.CheckLang(AscBidi.DIRECTION_FLAG.RTL);
        return [lang.Val, collector.CurLcid, lang.EastAsia].join(',');
      }
    `);
    assert.equal(run('scriptLanguages()'), '1036,1025,1041');
    assert.equal(run('api.asc_setDefaultLanguage(1036, true)'), true);
    assert.equal(run('scriptLanguages()'), '1036,1036,1036');
    run('api.Undo()');
    assert.equal(run('scriptLanguages()'), '1036,1025,1041');
    run('api.Redo()');
    assert.equal(run('scriptLanguages()'), '1036,1036,1036');
  });

  if (kind === 'word') {
    test('a cancelled document action does not report success', () => {
      const run = setup();
      run(`
        var setDefault = model.SetDefaultLanguage;
        model.SetDefaultLanguage = function(lang) {
          setDefault.call(this, lang);
          this.CancelAction();
        };
      `);
      assert.equal(run('api.asc_setDefaultLanguage(1036, true)'), null);
      assert.equal(run('languages()'), '2058,1033');
      assert.equal(run('api.asc_getDefaultLanguage()'), 1033);
    });
  } else {
    for (const method of ['StopAnimationPreview', 'checkChangesSize']) {
      test('slides can retry after an exception in ' + method, () => {
        const run = setup();
        run(`
          api.asc_setDefaultLanguage(1031);
          var target = '${method}' === 'checkChangesSize' ? api : model;
          var original = target.${method};
          target.${method} = function() {
            target.${method} = original;
            throw new Error('interrupted');
          };
        `);
        assert.equal(run('api.asc_setDefaultLanguage(1036, true)'), null);
        assert.equal(run('model.proofingActionDepth'), 0);
        assert.equal(run('api.asc_getDefaultLanguage()'), 1031);
        assert.equal(run('languages()'), '2058,1033');
        assert.equal(run('api.asc_setDefaultLanguage(1036, true)'), true);
        run('api.Undo()');
        assert.equal(run('api.asc_getDefaultLanguage()'), 1031);
      });
    }
  }

  test(kind + ' a lock prevents the whole operation', () => {
    const run = setup();
    const before = run('api.asc_getDefaultLanguage()');
    run('model.Document_Is_SelectionLocked = function() { return true; }');
    run('api.asc_setDefaultLanguage(1036, true)');
    assert.equal(run('languages()'), '2058,1033');
    assert.equal(run('api.asc_getDefaultLanguage()'), before);
  });

  test(kind + ' a protected part leaves the rest of the text unchanged', () => {
    const run = setup();
    const before = run('api.asc_getDefaultLanguage()');
    if (kind === 'word') {
      run('doc.GetAllContentControls = () => [{ CanBeEdited: () => false }]');
    } else {
      run('shape.getNoTextEdit = () => true');
    }
    assert.equal(run('api.asc_setDefaultLanguage(1036, true)'), false);
    assert.equal(run('languages()'), '2058,1033');
    assert.equal(run('api.asc_getDefaultLanguage()'), before);
  });
}
