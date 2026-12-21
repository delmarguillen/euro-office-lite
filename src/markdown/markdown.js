// The Markdown page: a rendered preview of a .md, and an editor beside it for
// the text: CodeMirror (vendor/codemirror.min.js), loaded the first time Edit
// is pressed, or the textarea if it does not load. Reached from the start screen, Open and Recents through
// bridge.js (_eoOpenMarkdown), which puts the file's token in the page's
// address (takePending). The file is read and written as bytes by markdown.rs; never
// through x2t or the ONLYOFFICE editors.
//
// The preview is the document's HTML after DOMPurify, inside an iframe
// sandboxed without allow-scripts: nothing from the document runs, and its
// links do not navigate. The page's own CSP (markdown.html) adds no inline
// script, no eval and no network.
(function() {
  'use strict';

  var tauri = window.__TAURI__;
  var invoke = tauri.core.invoke;
  var Text = window.EoMarkdownText;

  var START_PAGE = '../index.html';
  var RENDER_DELAY_MS = 250;
  // While modified, the text is copied for crash recovery at most this often.
  var RECOVERY_DELAY_MS = 3000;
  var SAVE_FILTERS = [{ name: 'Markdown', extensions: ['md', 'markdown'] }];
  var EXPORT_FILTERS = [{ name: 'HTML', extensions: ['html', 'htm'] }];
  var PREVIEW_STYLESHEET = 'markdown-preview.css';
  var SAVE_DENIED_ERROR = 'save-denied';
  var TOO_LARGE_ERROR = 'markdown-too-large';
  // markdown.rs refuses a file that is not UTF-8 text with this.
  var NOT_UTF8_ERROR = 'markdown-not-utf8';
  // The file is open in another window (new_window.rs, OPEN_ELSEWHERE).
  var OPEN_ELSEWHERE_ERROR = 'open-elsewhere';
  var CODEMIRROR_SCRIPT = 'vendor/codemirror.min.js';
  // A new document's name until its first save, and what Save As offers.
  var NEW_NAME = 'Untitled.md';
  // A new document is written with LF and no BOM.
  var NEW_FORMAT = { bom: false, eol: '\n' };

  // ── Interface text. Same language choice as bridge.js (_detectLang). ──
  var STRINGS = {
    en: {
      close: 'Close', edit: 'Edit', preview: 'Preview', save: 'Save', saveAs: 'Save as…',
      source: 'Markdown text', previewTitle: 'Preview',
      unsavedChanges: 'Unsaved changes',
      saveBeforeClose: 'Save changes before closing?', dontSave: 'Don’t save', cancel: 'Cancel',
      openFailed: 'Could not open file',
      recoverFailedMsg: 'The recovered document could not be opened. It is still offered on the start screen.',
      openErrorMsg: 'The file could not be opened.',
      openElsewhereMsg: 'This file is already open in another window. Use that window to work on it.',
      tooLargeMsg: 'The file is larger than 10 MB and cannot be opened as text.',
      notUtf8Msg: 'The file is not UTF-8 text. Opening it here could change it when saved.',
      saveError: 'Save error',
      saveErrorMsg: 'The file could not be saved.',
      saveElsewhereMsg: 'Could not save the file.\n\nThe file is open in another window. Nothing has been saved.',
      saveDeniedMsg: 'The file could not be saved.\n\nYou do not have permission to write to that location, or the file is read-only.',
      saveTooLargeMsg: 'The text is larger than 10 MB and cannot be saved.',
      remoteImageBlocked: 'Remote image not loaded',
      imageNotShown: 'Image not shown',
      documents: 'Documents', all: 'All',
      exportHtml: 'Export as HTML',
      exportError: 'Export error',
      exportErrorMsg: 'The HTML file could not be written.'
    },
    es: {
      close: 'Cerrar', edit: 'Editar', preview: 'Vista previa', save: 'Guardar', saveAs: 'Guardar como…',
      source: 'Texto Markdown', previewTitle: 'Vista previa',
      unsavedChanges: 'Cambios sin guardar',
      saveBeforeClose: '¿Desea guardar los cambios antes de cerrar?', dontSave: 'No guardar', cancel: 'Cancelar',
      openFailed: 'No se pudo abrir el archivo',
      recoverFailedMsg: 'No se pudo abrir el documento recuperado. Se sigue ofreciendo en la pantalla de inicio.',
      openErrorMsg: 'No se pudo abrir el archivo.',
      openElsewhereMsg: 'Este archivo ya está abierto en otra ventana. Usa esa ventana para trabajar con él.',
      tooLargeMsg: 'El archivo ocupa más de 10 MB y no se puede abrir como texto.',
      notUtf8Msg: 'El archivo no es texto UTF-8. Abrirlo aquí podría cambiarlo al guardar.',
      saveError: 'Error al guardar',
      saveErrorMsg: 'No se pudo guardar el archivo.',
      saveElsewhereMsg: 'No se pudo guardar el archivo.\n\nEl archivo está abierto en otra ventana. No se ha guardado nada.',
      saveDeniedMsg: 'No se pudo guardar el archivo.\n\nNo tienes permiso para escribir en esa ubicación o el archivo es de solo lectura.',
      saveTooLargeMsg: 'El texto ocupa más de 10 MB y no se puede guardar.',
      remoteImageBlocked: 'Imagen remota no cargada',
      imageNotShown: 'Imagen no mostrada',
      documents: 'Documentos', all: 'Todos',
      exportHtml: 'Exportar como HTML',
      exportError: 'Error al exportar',
      exportErrorMsg: 'No se pudo escribir el archivo HTML.'
    }
  };

  function detectLang() {
    var stored = null;
    try { stored = localStorage.getItem('eo-ui-lang'); } catch (e) {}
    var lang = (stored || navigator.language || 'en').toLowerCase();
    if (STRINGS[lang]) return lang;
    var prefix = lang.split('-')[0];
    return STRINGS[prefix] ? prefix : 'en';
  }

  var lang = detectLang();

  function t(key) {
    return STRINGS[lang][key] || STRINGS.en[key] || key;
  }

  function log(message) {
    invoke('js_log', { msg: '[MD] ' + message }).catch(function() {});
  }

  window.addEventListener('error', function(e) { log('error: ' + (e.message || e)); });
  window.addEventListener('unhandledrejection', function(e) {
    log('rejected: ' + ((e.reason && e.reason.message) || e.reason));
  });

  // ── Page elements ──
  var source = document.getElementById('md-source');
  var editorHost = document.getElementById('md-editor');
  var frame = document.getElementById('md-preview');
  var nameLabel = document.getElementById('md-name');
  var editButton = document.getElementById('md-edit');

  function applyStrings() {
    document.documentElement.lang = lang;
    var labelled = document.querySelectorAll('[data-i18n]');
    for (var i = 0; i < labelled.length; i++) {
      labelled[i].textContent = t(labelled[i].dataset.i18n);
    }
    source.setAttribute('aria-label', t('source'));
    frame.title = t('previewTitle');
  }

  // ── The open file ──
  // The file's own BOM, line end and bytes (EoMarkdownText.decode).
  var format = NEW_FORMAT;
  // The text last read or saved, and the one a save is writing
  // (EoMarkdownText.savedState): the document is modified while the editor
  // differs. savedState(null) for recovered text, modified until it is saved.
  var saveState = Text.savedState('');
  // False for a new document until its first save, which goes through Save As.
  var hasFile = false;
  var reportedModified = false;
  // The number the backend gave this page when it was reloaded with a
  // recovery copy (markdown_recovery_reload); null otherwise.
  var reloadedPage = null;
  var saving = false;
  var editRevision = 0;
  // The Save under way, its dialog included: Close and Quit wait for it while
  // it writes.
  var saveRun = Promise.resolve();

  // Set once CodeMirror has taken over from the textarea.
  var codeMirror = null;

  // Both editors give the text with LF line ends.
  function currentText() {
    if (codeMirror) return codeMirror.getText();
    return source.value;
  }

  function isModified() {
    return Text.unsavedChanges(saveState, currentText()).modified;
  }

  // set_document_modified gates the close warning in Rust and marks the title.
  // A reloaded page sends its number: the backend drops what a page before
  // the reload reports late (app_quit::report_modified).
  function reportModified(force) {
    var modified = isModified();
    if (modified === reportedModified && !force) return Promise.resolve();
    reportedModified = modified;
    return sendModified(modified);
  }

  function sendModified(modified) {
    return invoke('set_document_modified', { modified: modified, page: reloadedPage }).catch(function() {});
  }

  function base64ToBytes(base64) {
    var binary = atob(base64);
    var bytes = new Uint8Array(binary.length);
    for (var i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    return bytes;
  }

  // In slices: String.fromCharCode takes a limited number of arguments.
  function bytesToBase64(bytes) {
    var parts = [];
    for (var i = 0; i < bytes.length; i += 0x8000) {
      parts.push(String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000)));
    }
    return btoa(parts.join(''));
  }

  function errorText(error) {
    return String((error && error.message) || error || '');
  }

  // ── Preview ──
  var markdown = window.markdownit({ html: true, linkify: false, typographer: false })
    .use(window.markdownitFootnote)
    .use(window.markdownitTaskLists);

  var PURIFY_CONFIG = {
    FORBID_TAGS: ['style', 'form'],
    FORBID_ATTR: ['style', 'srcset', 'target'],
    RETURN_DOM_FRAGMENT: true
  };

  // markdown-it aligns table cells with a style attribute, which the CSP
  // refuses; the three alignments become classes before styles are dropped.
  window.DOMPurify.addHook('beforeSanitizeAttributes', function(node) {
    if (!node.getAttribute) return;
    var style = node.getAttribute('style') || '';
    var match = /^\s*text-align:\s*(left|right|center)\s*;?\s*$/.exec(style);
    if (match) node.setAttribute('class', 'eo-align-' + match[1]);
  });

  // Links do not navigate: only a jump inside the document (a footnote) keeps
  // its target. The address stays visible as the link's tooltip.
  window.DOMPurify.addHook('afterSanitizeAttributes', function(node) {
    if (!node.getAttribute) return;
    node.removeAttribute('xlink:href');
    var href = node.getAttribute('href');
    if (href === null) return;
    if (node.tagName === 'A' && href.charAt(0) === '#') return;
    node.removeAttribute('href');
    if (node.tagName === 'A') node.setAttribute('title', href);
  });

  // Local images, by their path inside the document's folder:
  // { url } once read, { failed: true } when refused, a Promise meanwhile.
  var images = new Map();

  function placeholder(text, alt) {
    var span = document.createElement('span');
    span.className = 'eo-image-placeholder';
    span.textContent = alt ? text + ': ' + alt : text;
    return span;
  }

  function imageFailed(img, kind) {
    var key = kind === 'remote' ? 'remoteImageBlocked' : 'imageNotShown';
    img.replaceWith(placeholder(t(key), img.getAttribute('alt')));
  }

  function placeImage(img) {
    var found = Text.classifyImageSource(img.getAttribute('src'));
    img.removeAttribute('src');
    if (found.kind !== 'local') {
      imageFailed(img, found.kind);
      return;
    }
    var cached = images.get(found.path);
    if (cached && cached.url) {
      img.setAttribute('src', cached.url);
      return;
    }
    if (cached && cached.failed) {
      imageFailed(img, 'refused');
      return;
    }
    if (!cached) loadImage(found.path);
  }

  function loadImage(path) {
    var loading = invoke('markdown_image', { src: path }).then(function(image) {
      images.set(path, { url: 'data:' + image.mime + ';base64,' + image.data });
    }, function(error) {
      log('image refused: ' + errorText(error));
      images.set(path, { failed: true });
    }).then(scheduleRender);
    images.set(path, loading);
  }

  // The document's HTML after DOMPurify, images still as written. Shared by
  // the preview and Export as HTML.
  function sanitizedFragment(text) {
    return window.DOMPurify.sanitize(markdown.render(text), PURIFY_CONFIG);
  }

  function previewFragment(text) {
    var fragment = sanitizedFragment(text);
    var imgs = fragment.querySelectorAll('img');
    for (var i = 0; i < imgs.length; i++) placeImage(imgs[i]);
    return fragment;
  }

  var renderTimer = null;

  function scheduleRender() {
    clearTimeout(renderTimer);
    renderTimer = setTimeout(render, RENDER_DELAY_MS);
  }

  // The body is replaced in place, so the preview keeps its scroll position.
  function render() {
    clearTimeout(renderTimer);
    var frameDocument = frame.contentDocument;
    if (!frameDocument || !frameDocument.body) return;
    frameDocument.body.replaceChildren(previewFragment(currentText()));
  }

  // The stylesheet is the page's own; the srcdoc document shares its base URL.
  function prepareFrame() {
    return new Promise(function(resolve) {
      frame.addEventListener('load', resolve, { once: true });
      frame.srcdoc = '<!DOCTYPE html><html><head><meta charset="utf-8">' +
        '<link rel="stylesheet" href="markdown-preview.css"></head>' +
        '<body class="markdown-body"></body></html>';
    });
  }

  // ── Editor ──
  // The script is added only when Edit is first pressed, so reading a file
  // never downloads or runs CodeMirror. Resolves to false if it fails.
  var codeMirrorLoading = null;

  function loadCodeMirror() {
    if (codeMirrorLoading) return codeMirrorLoading;
    codeMirrorLoading = new Promise(function(resolve) {
      var script = document.createElement('script');
      script.src = CODEMIRROR_SCRIPT;
      script.onload = function() { resolve(!!window.EoCodeMirror); };
      script.onerror = function() { resolve(false); };
      document.head.appendChild(script);
    });
    return codeMirrorLoading;
  }

  function onTextChanged() {
    editRevision++;
    reportModified(false);
    scheduleRender();
    scheduleRecoveryCopy();
  }

  // ── Crash recovery ──
  // While the text on screen is in no file, markdown_recovery_write keeps a
  // copy of the bytes Save would write in the app's recovery folder
  // (recovery.rs). Only this page drops the copy while the document is open,
  // with recovery_end: once a save has written the text on screen
  // (settleRecoveryCopy) and when the user discards the changes. The backend
  // drops it at exit. Writes and drops go one after another, in the order
  // they were asked for.
  //
  // The copy on disk is never of text older than the file's: a save writes
  // the file only after its own text is the copy (copyBeforeWrite), and the
  // copies that follow are of text typed later.
  var recoveryTimer = null;
  var recoveryWrite = Promise.resolve();
  var recoveryStopped = false;

  function scheduleRecoveryCopy() {
    if (recoveryTimer || recoveryStopped) return;
    recoveryTimer = setTimeout(writeRecoveryCopy, RECOVERY_DELAY_MS);
  }

  // `step` runs after the copies and drops already asked for.
  function queueRecoveryStep(step) {
    recoveryWrite = recoveryWrite.then(step).catch(function(error) {
      log('recovery copy failed: ' + errorText(error));
    });
    return recoveryWrite;
  }

  // Also while a save is being written: the backend leaves the copy alone.
  function writeRecoveryCopy() {
    recoveryTimer = null;
    if (recoveryStopped || !Text.needsRecoveryCopy(saveState, currentText())) return;
    var data = bytesToBase64(Text.encode(currentText(), format));
    queueRecoveryStep(function() {
      return invoke('markdown_recovery_write', { data: data });
    });
  }

  // For the start of a save's write; `data` is what it writes. Resolves once
  // the copies asked for before the save are on disk and, after them, `data`
  // is the copy: none of them can reach the disk after the file. A copy of
  // text typed from here on waits its turn behind this one.
  function copyBeforeWrite(data) {
    return queueRecoveryStep(function() {
      if (recoveryStopped) return null;
      return invoke('markdown_recovery_write', { data: data }).catch(releaseOlderCopy);
    });
  }

  // The copy on disk could not be replaced, and the file is about to hold
  // newer text. The backend lets go of it without deleting it: the start
  // screen offers it, and a reload opens the file.
  function releaseOlderCopy(error) {
    log('recovery copy before the save failed: ' + errorText(error));
    return invoke('recovery_end', { discard: false });
  }

  // For the end of a save's write; `written` when it wrote the file. The copy
  // on disk is of the text the save wrote or of text typed during it, and the
  // backend has kept it. Decided when its turn comes, with the text then on
  // screen:
  // - text that is in no file, which after a failed write can be the one it
  //   was writing: its copy replaces the one on disk in one step
  //   (recovery.rs, write_markdown_copy), without waiting for the timer.
  //   Nothing is dropped: the older copy stays until the new one is written.
  // - the text just written: the file holds it, and the copy is dropped.
  // - the text the file had, after a failed write: the copy stays.
  function settleRecoveryCopy(written) {
    return queueRecoveryStep(function() {
      if (recoveryStopped) return null;
      var text = currentText();
      if (Text.needsRecoveryCopy(saveState, text)) {
        var data = bytesToBase64(Text.encode(text, format));
        return invoke('markdown_recovery_write', { data: data });
      }
      if (!written) return null;
      return invoke('recovery_end', { discard: true });
    });
  }

  // No copy after this; resolves once the last one is written.
  function stopRecoveryCopies() {
    recoveryStopped = true;
    clearTimeout(recoveryTimer);
    recoveryTimer = null;
    return recoveryWrite;
  }

  // CodeMirror starts from the textarea's text, which stays as it was. It
  // refuses to start in a webview without adoptedStyleSheets (see the bundle's
  // entry.mjs), and the textarea is used instead.
  function startCodeMirror() {
    try {
      codeMirror = window.EoCodeMirror.createEditor({
        host: editorHost,
        text: source.value,
        label: t('source'),
        onChange: onTextChanged
      });
      return true;
    } catch (error) {
      log('CodeMirror failed: ' + errorText(error));
      codeMirror = null;
      return false;
    }
  }

  async function prepareEditor() {
    if (codeMirror) return;
    if (!(await loadCodeMirror())) {
      log('CodeMirror not loaded, using the textarea');
      return;
    }
    startCodeMirror();
  }

  function focusEditor() {
    if (codeMirror) {
      codeMirror.focus();
      return;
    }
    source.focus();
  }

  // ── Edit, save, close ──
  var editing = false;
  // Set once the page heads back to the start screen, whose bridge.js takes
  // the files still waiting in pending_open.rs.
  var leaving = false;

  async function setEditing(on) {
    editing = on;
    if (on) await prepareEditor();
    document.body.classList.toggle('editing', on);
    editorHost.hidden = !(on && codeMirror);
    source.hidden = !(on && !codeMirror);
    editButton.setAttribute('aria-pressed', on ? 'true' : 'false');
    editButton.dataset.i18n = on ? 'preview' : 'edit';
    editButton.textContent = t(editButton.dataset.i18n);
    if (on) focusEditor();
  }

  function saveErrorText(error) {
    var text = errorText(error);
    if (isOpenElsewhere(error)) return t('saveElsewhereMsg');
    if (text.indexOf(SAVE_DENIED_ERROR) === 0) return t('saveDeniedMsg');
    if (text.indexOf(TOO_LARGE_ERROR) === 0) return t('saveTooLargeMsg');
    return t('saveErrorMsg');
  }

  // A document with no file yet offers its name (NEW_NAME for a new one).
  // The backend decides the folder: for a recovered document, where it was
  // saved before; otherwise as for a new document in the editors.
  async function pickSaveTarget() {
    return invoke('pick_save_target', {
      filters: SAVE_FILTERS,
      requestedExt: 'md',
      suggestedName: hasFile ? null : currentName
    });
  }

  // Save writes over the open file; Save As (asNew) where the user picks. A
  // new document's first Save is a Save As. One at a time.
  function save(asNew) {
    if (saving) return saveRun;
    saving = true;
    saveRun = runSave(asNew);
    return saveRun;
  }

  // The backend counts the document as unsaved from here until the write ends
  // and the recovery copy is settled (app_quit::has_unsaved_changes), also
  // when the text goes back to the saved one meanwhile: the file is about to
  // change.
  async function writeSave(text, data, target, pending) {
    saveState = Text.afterSaveEvent(saveState, { type: 'write-start', text: text });
    var written = false;
    try {
      await pending;
      await copyBeforeWrite(data);
      var name = await invoke('save_markdown', { data: data, token: target ? target.token : null });
      if (!name) throw new Error('save not acknowledged');
      written = true;
      return name;
    } finally {
      saveState = Text.afterSaveEvent(saveState, { type: 'write-end', ok: written });
      await settleRecoveryCopy(written);
      // The backend ends no save on its own. The modified flag goes first, so
      // it never sees both off while the text on screen is not the saved one.
      await reportModified(true);
    }
  }

  async function runSave(asNew) {
    if (!hasFile) asNew = true;
    try {
      // An unmodified Save As must gate native Quit while its picker is
      // open, too. No edit is invented just to hold the window open.
      var pending = invoke('set_save_pending', { pending: true });
      // An in-place Save takes its text immediately, before any await.
      if (asNew) await pending;
      var target = asNew ? await pickSaveTarget() : null;
      if (asNew && !target) return;
      // The page was closed while the dialog was open.
      if (leaving) return;
      var text = currentText();
      var data = bytesToBase64(Text.encode(text, format));
      var name = await writeSave(text, data, target, pending);
      hasFile = true;
      // Relative images now resolve against the new file's folder.
      if (target) {
        images.clear();
        render();
      }
      showName(name);
      await invoke('set_window_title', { name: name }).catch(function() {});
      // The new title carries no mark: report the state again even if unchanged.
      await reportModified(true);
      return true;
    } catch (error) {
      log('save failed: ' + errorText(error));
      await tauri.dialog.message(saveErrorText(error), { title: t('saveError'), kind: 'error' });
    } finally {
      if (pending) {
        // A page reloaded while saving may finish after the new page
        // started a save. End only the operation this page began.
        var id = await pending.catch(function() {});
        await invoke('set_save_pending', { pending: false, id: id }).catch(function() {});
      }
      saving = false;
    }
  }

  async function leaveToStart() {
    leaving = true;
    await sendModified(false);
    // As bridge.js's _forceReload: the process outlives the page, and without
    // this the other windows would still be told the file is open here.
    await invoke('close_document').catch(function() {});
    window.location.href = START_PAGE;
  }

  // One decision across Close, the window button and Quit. A write (or its
  // picker) already in progress must finish successfully. A second save or
  // an edit while waiting invalidates the decision, even after an undo.
  var closeDialogOpen = false;
  async function requestClose(closeWindow) {
    if (closeDialogOpen || leaving) return;
    closeDialogOpen = true;
    try {
      await started;
      if (leaving) return;
      var revision = editRevision;
      var pending = saveRun;
      var discard = false;
      if (saving && !(await pending)) return;
      if (editRevision !== revision || pending !== saveRun || leaving) return;
      if (isModified()) {
        var buttons = { yes: t('save'), no: t('dontSave'), cancel: t('cancel') };
        var choice = await tauri.dialog.message(t('saveBeforeClose'),
          { title: t('unsavedChanges'), kind: 'warning', buttons: buttons });
        if (editRevision !== revision || pending !== saveRun || leaving) return;
        discard = choice === buttons.no;
        if (!discard) {
          if (choice !== buttons.yes) return;
          pending = save(false);
          if (!(await pending)) return;
        }
      }
      function canLeave() {
        return !leaving && !saving && pending === saveRun && revision === editRevision &&
          (discard || Text.closeAction(saveState, currentText()) === 'close');
      }
      if (!canLeave()) return;
      await stopRecoveryCopies();
      if (!canLeave()) return;
      document.body.inert = true;
      if (closeWindow) {
        // The exit itself drops the copy (main.rs, RunEvent::Exit).
        await invoke('force_close');
        leaving = true;
      } else {
        await invoke('recovery_end', { discard: true }).catch(function() {});
        await leaveToStart();
      }
    } catch (error) {
      log('close failed: ' + errorText(error));
    } finally {
      if (!leaving && recoveryStopped) {
        document.body.inert = false;
        recoveryStopped = false;
        scheduleRecoveryCopy();
      }
      closeDialogOpen = false;
    }
  }

  function closeDocument() { return requestClose(false); }
  tauri.event.listen('confirm-close', function() { return requestClose(true); });

  // Another document opens in a new window, as from the editors (bridge.js,
  // _eoOpenInNewWindow). This one stays as it is, saved or not.
  async function openAnother() {
    var file = await invoke('pick_document', { documents: t('documents'), all: t('all') });
    if (!file || !file.token) return;
    await openInNewWindow(file);
  }

  // The backend answers 'already-open' for this document itself (nothing to
  // do) and OPEN_ELSEWHERE for a file another window has open. A template the
  // Finder hands over (file.newDocument) starts a new document there instead
  // of being edited (new_document_in_new_window).
  async function openInNewWindow(file) {
    var command = file.newDocument ? 'new_document_in_new_window' : 'open_in_new_window';
    var result;
    try {
      result = await invoke(command, { token: file.token });
    } catch (error) {
      log('open in new window failed: ' + errorText(error));
      await tauri.dialog.message(t('openErrorMsg'), { title: t('openFailed'), kind: 'error' });
      return;
    }
    if (isOpenElsewhere(result)) await showOpenFailed(result);
  }

  // ── Files the Finder hands over (pending_open.rs) ──
  // bridge.js opens them on the other pages. Here each one opens in a new
  // window, as Ctrl+O does, and this document stays. One drain at a time;
  // an event during a drain makes it read the queue again.
  var draining = false;
  var drainAgain = false;

  async function drainPendingOpens() {
    if (draining) {
      drainAgain = true;
      return;
    }
    draining = true;
    try {
      do {
        drainAgain = false;
        while (await openNextPending()) {}
      } while (drainAgain);
    } catch (error) {
      log('pending file unavailable: ' + errorText(error));
    } finally {
      draining = false;
    }
  }

  // False when nothing was waiting or the page is leaving.
  async function openNextPending() {
    if (leaving) return false;
    var file = await invoke('take_pending_open_file');
    if (!file) return false;
    await openInNewWindow(file);
    return true;
  }

  // Ctrl+S, Ctrl+Shift+S, Ctrl+O and Ctrl+W, wherever the focus is: this
  // listens on the document in the capture phase, before CodeMirror's keymap.
  // Ctrl+Q is the app menu's (app_quit.rs).
  var SHORTCUTS = {
    s: function(e) { save(e.shiftKey); },
    o: function() { openAnother(); },
    w: function() { closeDocument(); }
  };

  function onKeyDown(e) {
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    var action = SHORTCUTS[e.key.toLowerCase()];
    if (!action) return;
    if (e.key.toLowerCase() !== 's' && e.shiftKey) return;
    e.preventDefault();
    e.stopPropagation();
    action(e);
  }

  // ── Export as HTML ──
  // A file that stands alone: the sanitized HTML of the preview, its
  // stylesheet in a <style>, no script. Local images keep the reference
  // written in the document (relative to the .md); remote and refused ones
  // become the preview's placeholder.
  var exporting = false;

  function exportFragment(text) {
    var fragment = sanitizedFragment(text);
    var imgs = fragment.querySelectorAll('img');
    for (var i = 0; i < imgs.length; i++) {
      var found = Text.classifyImageSource(imgs[i].getAttribute('src'));
      if (found.kind !== 'local') imageFailed(imgs[i], found.kind);
    }
    return fragment;
  }

  // The preview's stylesheet as text, from the frame that already loaded it:
  // the page's CSP does not let it fetch the file.
  function previewStyles() {
    var sheets = frame.contentDocument.styleSheets;
    for (var i = 0; i < sheets.length; i++) {
      if (!sheets[i].href || !sheets[i].href.endsWith(PREVIEW_STYLESHEET)) continue;
      return Array.prototype.map.call(sheets[i].cssRules, function(rule) { return rule.cssText; }).join('\n');
    }
    throw new Error('the preview stylesheet is not loaded');
  }

  function baseName(name) {
    return name.replace(/\.(md|markdown)$/i, '');
  }

  function exportTitle(fragment) {
    var heading = fragment.querySelector('h1, h2, h3, h4, h5, h6');
    var text = heading ? heading.textContent.trim() : '';
    return text || baseName(currentName);
  }

  // The stylesheet goes into the serialized text: a <style> added to the
  // document breaks the page's style-src, which that document shares. The
  // first </head> is the head's own, since the title's text is escaped.
  function withStyles(html, css) {
    return html.replace('</head>', function() { return '<style>' + css + '</style></head>'; });
  }

  // The exported file's text. Built in a document of its own, which loads
  // and runs nothing; the CSP <meta> is one more stop for scripts.
  function exportHtmlText(text) {
    var fragment = exportFragment(text);
    var doc = document.implementation.createHTMLDocument(exportTitle(fragment));
    var charset = doc.createElement('meta');
    charset.setAttribute('charset', 'utf-8');
    doc.head.prepend(charset);
    var policy = doc.createElement('meta');
    policy.setAttribute('http-equiv', 'Content-Security-Policy');
    policy.setAttribute('content', "script-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'");
    charset.after(policy);
    doc.body.className = 'markdown-body';
    doc.body.appendChild(doc.importNode(fragment, true));
    var html = withStyles(doc.documentElement.outerHTML, previewStyles());
    return '<!DOCTYPE html>\n' + html + '\n';
  }

  async function exportHtml() {
    if (exporting) return;
    exporting = true;
    try {
      var target = await invoke('pick_save_target', {
        filters: EXPORT_FILTERS,
        requestedExt: 'html',
        suggestedName: baseName(currentName) + '.html'
      });
      if (!target) return;
      var html = new TextEncoder().encode(exportHtmlText(currentText()));
      await invoke('export_markdown_html', { data: bytesToBase64(html), token: target.token });
    } catch (error) {
      log('export failed: ' + errorText(error));
      await tauri.dialog.message(t('exportErrorMsg'), { title: t('exportError'), kind: 'error' });
    } finally {
      exporting = false;
    }
  }

  // ── Opening ──
  // { token } for a file, { new: true } for New Markdown, { recover: id } for
  // a document offered on the start screen, or null. It comes in the address
  // (bridge.js, _eoGoToMarkdownPage) and is taken out of it, and out of the
  // history, at once: a reload finds none and goes to startReloaded.
  function takePending() {
    var params = new URLSearchParams(window.location.search);
    if (window.location.search) history.replaceState(null, '', window.location.pathname);
    if (params.get('new')) return { new: true };
    if (params.get('recover')) return { recover: params.get('recover') };
    if (params.get('token')) return { token: params.get('token') };
    return null;
  }

  function isOpenElsewhere(error) {
    return errorText(error) === OPEN_ELSEWHERE_ERROR;
  }

  // The same warning bridge.js shows (_eoShowOpenElsewhere).
  function showOpenFailed(error) {
    if (isOpenElsewhere(error)) {
      return tauri.dialog.message(t('openElsewhereMsg'), { title: t('openFailed'), kind: 'warning' });
    }
    return tauri.dialog.message(openErrorText(error), { title: t('openFailed'), kind: 'error' });
  }

  function openErrorText(error) {
    if (error && error.code === 'not-utf8') return t('notUtf8Msg');
    if (errorText(error).indexOf(NOT_UTF8_ERROR) === 0) return t('notUtf8Msg');
    if (errorText(error).indexOf(TOO_LARGE_ERROR) === 0) return t('tooLargeMsg');
    return t('openErrorMsg');
  }

  var currentName = '';

  function showName(name) {
    currentName = name;
    nameLabel.textContent = name;
    nameLabel.title = name;
  }

  // A reload of this page without a recovery copy reopens the open document
  // through current_document.
  async function readFile(pending) {
    var file = pending || await invoke('current_document').catch(function() { return null; });
    if (!file) throw new Error('no file to open');
    var opened = await invoke('read_markdown', { token: file.token });
    var decoded = Text.decodeFile(base64ToBytes(opened.data));
    return { name: opened.name, decoded: decoded };
  }

  // A recovery copy this page took but cannot show. The backend lets go of it
  // without deleting it, so the start screen offers it again; never through
  // read_markdown, which would delete it.
  async function releaseRecoveryCopy(error) {
    await letGoOfRecoveryCopy(error);
    await showThenLeave(showRecoverFailed);
  }

  async function letGoOfRecoveryCopy(error) {
    log('recovery copy not shown: ' + errorText(error));
    await invoke('recovery_end', { discard: false }).catch(function() {});
  }

  // The same for a reloaded page, which also ends the saves the page before
  // it counted (endSavesOfThePageBefore): the copy is no longer this
  // process's to delete. A page whose reload failed has no number, and
  // those saves stay counted until a document opens.
  async function releaseReloadedCopy(error) {
    await letGoOfRecoveryCopy(error);
    await endSavesOfThePageBefore();
    await showThenLeave(showRecoverFailed);
  }

  // The backend keeps counting the saves the page before the reload began
  // and never ended, so an exit asks while the text that page showed may be
  // in the recovery copy alone. It forgets them here, once this page has
  // reported its own modified flag, and only for the page of the last
  // reload: this one's number (reloadedPage).
  function endSavesOfThePageBefore() {
    if (reloadedPage === null) return Promise.resolve();
    return invoke('markdown_reload_reported', { page: reloadedPage }).catch(function() {});
  }

  function showRecoverFailed() {
    return tauri.dialog.message(t('recoverFailedMsg'), { title: t('openFailed'), kind: 'error' });
  }

  // The page has nothing to stay on: it goes back to the start screen even
  // when the message could not be shown.
  async function showThenLeave(showMessage) {
    try {
      await showMessage();
    } catch (error) {
      log('message not shown: ' + errorText(error));
    } finally {
      await leaveToStart();
    }
  }

  async function startNew(framed) {
    await invoke('new_markdown').catch(function(error) { log('new failed: ' + errorText(error)); });
    showName(NEW_NAME);
    invoke('set_window_title', { name: NEW_NAME }).catch(function() {});
    await framed;
    render();
    await setEditing(true);
  }

  // The folder stays where it was if this fails: the start screen offers it
  // again, and nothing here discards it.
  async function startRecovered(framed, id) {
    var recovered;
    try {
      recovered = await invoke('markdown_recovery_load', { id: id });
    } catch (error) {
      log('recover failed: ' + errorText(error));
      await showThenLeave(showRecoverFailed);
      return;
    }
    // Loaded, the session is this process's now: a failure lets go of it.
    var decoded;
    try {
      decoded = Text.decode(base64ToBytes(recovered.data));
    } catch (error) {
      await releaseRecoveryCopy(error);
      return;
    }
    format = decoded;
    source.value = decoded.text;
    saveState = Text.savedState(null);
    showName(recovered.name);
    // set_document_modified marks the title it finds: the name goes first.
    await invoke('set_window_title', { name: recovered.name }).catch(function() {});
    await reportModified(true);
    await framed;
    render();
    await setEditing(true);
  }

  // A reload (F5, devtools) while the document had a recovery copy: the
  // copy comes back and stays until saved or discarded
  // (markdown_recovery_reload). Marked modified, unless the file already
  // holds its bytes: the text is then the file's, and the copy is dropped as
  // after any save (settleRecoveryCopy) or when the document closes. False
  // when there is no copy: the page then opens the file. The backend answers
  // once a write the page before the reload left running has ended, and
  // counts that page's saves as unsaved until this one has reported its
  // modified flag.
  async function startReloaded(framed) {
    var reloaded;
    try {
      reloaded = await invoke('markdown_recovery_reload');
    } catch (error) {
      await releaseReloadedCopy(error);
      return true;
    }
    if (!reloaded) return false;
    reloadedPage = reloaded.page;
    var decoded;
    try {
      decoded = Text.decode(base64ToBytes(reloaded.data));
    } catch (error) {
      await releaseReloadedCopy(error);
      return true;
    }
    format = decoded;
    hasFile = reloaded.hasFile;
    source.value = decoded.text;
    saveState = Text.savedState(reloaded.modified ? null : decoded.text);
    showName(reloaded.name);
    // set_document_modified marks the title it finds: the name goes first.
    await invoke('set_window_title', { name: reloaded.name }).catch(function() {});
    await reportModified(true);
    await endSavesOfThePageBefore();
    await framed;
    render();
    await setEditing(true);
    return true;
  }

  async function start() {
    applyStrings();
    var framed = prepareFrame();
    var pending = takePending();
    if (pending && pending.new) {
      await startNew(framed);
      return;
    }
    if (pending && pending.recover) {
      await startRecovered(framed, pending.recover);
      return;
    }
    if (!pending && await startReloaded(framed)) return;
    var file;
    try {
      file = await readFile(pending);
    } catch (error) {
      log('open failed: ' + errorText(error));
      await showThenLeave(function() { return showOpenFailed(error); });
      return;
    }
    format = file.decoded;
    hasFile = true;
    source.value = file.decoded.text;
    saveState = Text.savedState(source.value);
    showName(file.name);
    invoke('set_window_title', { name: file.name }).catch(function() {});
    await framed;
    render();
  }

  // What the user does to the document, listened for once it is on screen:
  // before that there is no text to edit, save or export.
  function listenToUser() {
    source.addEventListener('input', onTextChanged);
    document.addEventListener('keydown', onKeyDown, true);
    frame.contentDocument.addEventListener('keydown', onKeyDown, true);
    editButton.addEventListener('click', function() { setEditing(!editing); });
    document.getElementById('md-save').addEventListener('click', function() { save(false); });
    document.getElementById('md-save-as').addEventListener('click', function() { save(true); });
    document.getElementById('md-export').addEventListener('click', exportHtml);
  }

  // Close waits for the document itself (requestClose).
  document.getElementById('md-close').addEventListener('click', closeDocument);

  tauri.event.listen('pending-open-file', drainPendingOpens);

  // Settles once the document is on screen, or the page is leaving.
  var started = start().catch(function(error) { log('start failed: ' + errorText(error)); });

  // The event for a file queued before this page listened is gone: the
  // queue is read once the page has started.
  started.then(listenToUser).then(drainPendingOpens);
})();
