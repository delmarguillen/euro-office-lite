const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

var ClipboardHelper = (function() {
  // Names read_clipboard_image already saved into the document's media/.
  var stagedImages = new Set();
  async function readNativeClipboardImage() {
    try {
      var result = await window.__TAURI__.core.invoke('read_clipboard_image');
      if (result) stagedImages.add(result);
      return result || null;
    } catch(e) {
      window._eoLog('[EO] Clipboard image read failed: ' + (e.message || e));
      return null;
    }
  }
  function extractImageUriFromPaste(clipboardData) {
    if (!clipboardData) return null;
    var uri = clipboardData.getData('text/uri-list');
    if (!uri) return null;
    uri = uri.trim().split('\n')[0].trim();
    if (!uri) return null;
    var lower = uri.toLowerCase();
    var imageExts = ['.png', '.jpg', '.jpeg', '.gif', '.bmp', '.svg', '.webp', '.ico'];
    var isImage = false;
    for (var i = 0; i < imageExts.length; i++) {
      if (lower.endsWith(imageExts[i])) { isImage = true; break; }
    }
    if (!isImage) return null;
    if (uri.indexOf('file://') === 0) {
      uri = uri.substring(7);
      uri = decodeURIComponent(uri);
    }
    return uri;
  }
  function installUrlPipelineOverrides(AscCommon) {
    if (!AscCommon || !AscCommon.g_oDocumentUrls) return;
    var origGetUrl = AscCommon.g_oDocumentUrls.getUrl;
    AscCommon.g_oDocumentUrls.getUrl = function(strPath) {
      if (strPath && (strPath.indexOf('data:') === 0 || strPath.indexOf('blob:') === 0))
        return strPath;
      return origGetUrl.call(this, strPath);
    };
    var origGetImageUrl = AscCommon.g_oDocumentUrls.getImageUrl;
    AscCommon.g_oDocumentUrls.getImageUrl = function(strPath) {
      if (strPath && (strPath.indexOf('data:') === 0 || strPath.indexOf('blob:') === 0))
        return strPath;
      return origGetImageUrl.call(this, strPath);
    };
    if (AscCommon.sendImgUrls) {
      var origSendImgUrls = AscCommon.sendImgUrls;
      AscCommon.sendImgUrls = function(api, images, callback) {
        var hasSpecialUrls = false;
        for (var i = 0; i < images.length; i++) {
          if (images[i] && (images[i].indexOf('data:') === 0 || images[i].indexOf('blob:') === 0)) {
            hasSpecialUrls = true;
            break;
          }
        }
        if (!hasSpecialUrls) {
          return origSendImgUrls.call(this, api, images, callback);
        }
        var results = [];
        for (var i = 0; i < images.length; i++) {
          var img = images[i];
          if (img && (img.indexOf('data:') === 0 || img.indexOf('blob:') === 0)) {
            results.push({ url: img, path: img });
          } else {
            // As sdkjs's own desktop sendImgUrls does: an image of another
            // document is copied in and a web one downloaded, mixed batch or not.
            var local = window.AscDesktopEditor.LocalFileGetImageUrl(img);
            results.push({ url: AscCommon.g_oDocumentUrls.getUrl(local), path: local });
          }
        }
        callback(results);
      };
    }
  }
  // Detects clipboard text that is really a file-manager copy of one image
  // file (Nautilus and friends publish the path as the plain-text flavor, so
  // a text-first probe order would paste the path as text). Multi-line text
  // is rejected: multi-file copies deliberately keep pasting as text.
  // Extension list matches clipboard.rs, without tif/tiff: the WebView has no
  // TIFF decoder and main.rs's content-type map does not cover them either.
  function looksLikeImageFilePath(str) {
    if (!str || typeof str !== 'string') return false;
    if (str.indexOf('\n') !== -1 || str.indexOf('\r') !== -1) return false;
    var s = str.trim();
    if (!s) return false;
    if (s.indexOf('file://') === 0) {
      try { s = decodeURIComponent(s.substring(7)); } catch(e) { return false; }
    }
    var isAbsolute = s.charAt(0) === '/' || /^[A-Za-z]:[\\/]/.test(s);
    if (!isAbsolute) return false;
    var lower = s.toLowerCase();
    var imageExts = ['.png', '.jpg', '.jpeg', '.gif', '.bmp', '.svg', '.webp', '.ico'];
    for (var i = 0; i < imageExts.length; i++) {
      if (lower.endsWith(imageExts[i])) return true;
    }
    return false;
  }
  // An absolute local path, as extractImageUriFromPaste returns a file:// URI.
  function isLocalFilePath(path) {
    return path.charAt(0) === '/' || /^[A-Za-z]:[\\/]/.test(path);
  }
  function isStagedImage(name) {
    return stagedImages.has(name);
  }
  return {
    readNativeClipboardImage: readNativeClipboardImage,
    isStagedImage: isStagedImage,
    isLocalFilePath: isLocalFilePath,
    extractImageUriFromPaste: extractImageUriFromPaste,
    looksLikeImageFilePath: looksLikeImageFilePath,
    installUrlPipelineOverrides: installUrlPipelineOverrides
  };
})();

// True when an HTML clipboard flavor is nothing but an image reference (the
// shape a browser's "Copy Image" produces: optional meta/html scaffolding
// around a single <img>). Used to tell image pastes apart from rich text.
function _eoHtmlIsJustImage(html) {
  if (!html || !/<img[\s>]/i.test(html)) return false;
  var stripped = html
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/<\/?(?:html|head|body|meta|img)[^>]*>/gi, '');
  return stripped.trim() === '';
}

// True when an HTML clipboard flavor is a copy made inside the editor: sdkjs
// puts its binary in an element's class behind one of these tags. Plain string
// work, so it also runs where there is no DOM (and in the Node checks).
function _eoHtmlIsEditorCopy(html) {
  if (!html || typeof html !== 'string') return false;
  var tags = ['docData;', 'xslData;', 'pptData;', 'pdfData;'];
  var classAttr = /\sclass\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))/gi;
  var match;
  while ((match = classAttr.exec(html)) !== null) {
    var value = match[1] !== undefined ? match[1] : match[2] !== undefined ? match[2] : match[3];
    for (var i = 0; i < tags.length; i++) {
      if (value.indexOf(tags[i]) !== -1) return true;
    }
  }
  return false;
}

// A clipboard read that gives up after `ms` (null then, or on error), so a
// read that hangs never blocks a paste path on its way to its own fallbacks.
function _eoReadClipboardWithin(command, ms) {
  return Promise.race([
    invoke(command),
    new Promise(function(resolve) { setTimeout(function() { resolve(null); }, ms); })
  ]).catch(function(e) {
    window._eoLog('[EO] Clipboard ' + command + ' failed: ' + (e.message || e));
    return null;
  });
}

// Kept short: every paste waits on it, and a clipboard arboard cannot see only times out.
var EO_CLIPBOARD_HTML_WAIT_MS = 850;

// For the paste paths that never see a paste event (the Paste menu, Ctrl+V
// with a non-Latin layout on Linux), checked before text and image as sdkjs's
// own paste does: the clipboard has one owner, so with the editor's binary in
// its HTML any text (a sheet's active cell) or image (a render of the
// selection) is part of that same copy. Pastes it as sdkjs's paste handler
// does with an event's HTML. Returns the result to log, or null when the
// clipboard holds no editor copy and the caller goes on as before.
async function _eoPasteEditorCopyFirst(ref) {
  var html = await _eoReadClipboardWithin('read_clipboard_html', EO_CLIPBOARD_HTML_WAIT_MS);
  if (!_eoHtmlIsEditorCopy(html)) return null;
  // sdkjs hands its HTML paste the text flavor too ("keep text only" uses it).
  var text = await _eoReadClipboardWithin('read_clipboard_text', 1200);
  var cb = ref.ew && ref.ew.AscCommon && ref.ew.AscCommon.g_clipboardBase;
  var api = cb && cb.Api;
  if (!api || !cb.CommonIframe_PasteStart || !api.incrementCounterLongAction) {
    // Without sdkjs's HTML paste, the old order still pastes the text or image.
    window._eoLog('[EO] internal html paste unavailable, falling back');
    return null;
  }
  if (api.isLongAction && api.isLongAction()) return 'internal-html-busy';
  // sdkjs cuts the event's HTML after </html> the same way.
  var end = html.indexOf('</html>');
  if (end !== -1) html = html.substring(0, end + '</html>'.length);
  // _private_onpaste's sequence; CommonIframe_PasteStart ends in Paste_End,
  // which lowers the long-action counter again.
  cb.PasteFlag = true;
  api.incrementCounterLongAction();
  cb.pastedFrom = null;
  try {
    cb.CommonIframe_PasteStart(html, typeof text === 'string' ? text : '');
  } catch(e) {
    // A throw before Paste_End would leave the editor locked in a long action.
    if (cb.PasteFlag && cb.Paste_End) cb.Paste_End();
    window._eoLog('[EO] internal html paste error: ' + (e.message || e));
    return 'internal-html-error';
  }
  return 'internal-html';
}

// Linux Ctrl+V runs two paths for one keystroke: the keydown reads the native
// clipboard for an image (Issue #24) and WebKitGTK's paste event feeds sdkjs.
// Each keystroke gets a token through which its paste event tells the native
// read what the clipboard carried.
var LinuxPasteGuard = (function() {
  var BINARY_TAGS = ['xslData;', 'docData;', 'pptData;', 'pdfData;'];
  // The paste event lands 25-60 ms after the keydown; past this it is taken
  // as not coming, and the native image goes in.
  var VERDICT_WAIT_MS = 400;
  // Oldest first: each paste event belongs to the oldest keystroke still
  // waiting, so a second Ctrl+V never takes over the first one's event.
  var pending = [];

  // sdkjs's own searchBinaryClass (common/wordcopypaste.js), which it runs on
  // the body of the pasted HTML: down the first element child of each level,
  // looking for its binary tag in that element's class.
  function findBinaryClass(node) {
    while (node && node.children && node.children[0]) {
      var child = node.children[0];
      var cls = child.getAttribute('class');
      if (cls != null) {
        for (var i = 0; i < BINARY_TAGS.length; i++) {
          if (cls.indexOf(BINARY_TAGS[i]) > -1) return cls;
        }
      }
      node = child;
    }
    return null;
  }

  // sdkjs's own copy: "asc_internalData2;" in text/x-custom (classic copy), or
  // its binary in the HTML (also the navigator.clipboard copy, which has no
  // custom type but a PNG of the selection, so it must not count as an image).
  function isEditorCopy(custom, html) {
    if ((custom || '').indexOf('asc_internalData2;') === 0) return true;
    if (!html) return false;
    try {
      var doc = new DOMParser().parseFromString(html, 'text/html');
      return findBinaryClass(doc.body) !== null;
    } catch(e) {
      return false;
    }
  }

  // Keydown: a token whose `settled` promise gives the paste event's verdict
  // ('internal', 'external'), or null when no paste event came in time.
  function beginKeystroke() {
    var token = { verdict: null };
    token.settled = new Promise(function(resolve) { token.resolve = resolve; });
    pending.push(token);
    setTimeout(function() {
      var at = pending.indexOf(token);
      if (at !== -1) pending.splice(at, 1);
      token.resolve(null);
    }, VERDICT_WAIT_MS);
    return token;
  }

  // Paste event: true when sdkjs must not paste, because the keystroke's
  // native read inserts the image instead (a browser image copy would
  // otherwise land twice). The editor's own copies always go to sdkjs.
  function onPaste(cd) {
    var token = pending.shift();
    if (!token) return false;
    var plain = '', html = '', custom = '';
    try {
      plain = (cd && cd.getData('text/plain')) || '';
      html = (cd && cd.getData('text/html')) || '';
      custom = (cd && cd.getData('text/x-custom')) || '';
    } catch(e) {}
    var internal = isEditorCopy(custom, html);
    token.verdict = internal ? 'internal' : 'external';
    token.resolve(token.verdict);
    return !internal && !plain && (!html || _eoHtmlIsJustImage(html));
  }

  // Native read found an image: hand it to `insert` once the paste event has
  // spoken, unless that event carried the editor's own copy (sdkjs pastes it;
  // the image would be a picture of the copied slide or selection). `insert`
  // returns whether it went in.
  function afterNativeImage(token, imageFile, insert) {
    var readAt = Date.now();
    return token.settled.then(function(verdict) {
      var waited = Date.now() - readAt;
      if (verdict === 'internal') {
        window._eoLog('[EO] Ctrl+V: native image skipped, the editor pasted its own copy');
        return false;
      }
      if (!insert(imageFile)) return false;
      window._eoLog('[EO] Ctrl+V: clipboard image inserted ' + imageFile +
        ' (paste verdict ' + verdict + ', waited ' + waited + ' ms)');
      return true;
    });
  }

  return {
    isEditorCopy: isEditorCopy,
    beginKeystroke: beginKeystroke,
    onPaste: onPaste,
    afterNativeImage: afterNativeImage
  };
})();
// For checking the detection in a real webview from the inspector.
window._eoIsEditorCopy = LinuxPasteGuard.isEditorCopy;

// Replays the SDK's own internal copy buffer, mirroring what sdkjs's
// Button_Paste does when the system clipboard is unreachable. Used when a
// clipboard probe times out because our webview owns the X11 selection and
// arboard cannot read it: in that state the last in-app copy
// IS the clipboard content. Returns true if something was pasted.
function _eoPasteFromLastCopyBinary(ref) {
  if (!ref.editor || !ref.ew || !ref.ew.AscCommon) return false;
  var fmt = ref.ew.AscCommon.c_oAscClipboardDataFormat;
  var cb = ref.ew.AscCommon.g_clipboardBase;
  var last = cb && cb.LastCopyBinary;
  if (!last || !last.length) return false;
  var internalData = null, textData = null;
  for (var i = 0; i < last.length; i++) {
    if (fmt.Internal === last[i].type) internalData = last[i].data;
    else if (fmt.Text === last[i].type) textData = last[i].data;
  }
  if (internalData !== null) ref.editor.asc_PasteData(fmt.Internal, internalData, null, textData);
  else ref.editor.asc_PasteData(last[0].type, last[0].data, null, textData);
  return true;
}

// A local file from text/uri-list goes in as an image only when the backend
// finds it on the clipboard and grants it to copy-to-media. Otherwise the
// paste goes in as its plain text, as the SDK would have pasted it.
function _eoPasteUriImage(target, imagePath, text) {
  if (!ClipboardHelper.isLocalFilePath(imagePath)) {
    target.editor.AddImageUrl([imagePath]);
    return;
  }
  var targetDoc = _eoOpenDocumentUrl(target);
  invoke('grant_pasted_image', { path: imagePath })
    .catch(function() { return false; })
    .then(function(granted) {
      var now = _getEditor();
      if (!now.editor || now.editor !== target.editor || _eoOpenDocumentUrl(now) !== targetDoc) {
        window._eoLog('[EO] paste: dropped, the document changed while waiting');
        return;
      }
      if (granted) {
        now.editor.AddImageUrl([imagePath]);
        return;
      }
      _eoPasteText(now, text);
    });
}

function _eoPasteText(ref, text) {
  if (!text || !ref.ew || !ref.ew.AscCommon) return;
  var fmt = ref.ew.AscCommon.c_oAscClipboardDataFormat;
  ref.editor.asc_PasteData(fmt.Text, text);
}

// Issue #23: with a non-Latin keyboard layout active (e.g. Cyrillic), WebKitGTK
// reports the layout character in KeyboardEvent.key/keyCode ("м" instead of "v",
// keyCode from the keysym), so sdkjs/web-apps shortcut handlers stop matching.
// CEF (upstream desktop) normalizes to the US layout automatically; WebKitGTK
// does not. With Ctrl/Alt/Meta held, map the physical key (event.code) back to
// its US-layout equivalent before the event reaches any other handler.
var KeyboardLayoutShim = (function() {
  var CODE_TO_US = {
    'Semicolon': [186, ';'], 'Equal': [187, '='], 'Comma': [188, ','],
    'Minus': [189, '-'], 'Period': [190, '.'], 'Slash': [191, '/'],
    'Backquote': [192, '`'], 'BracketLeft': [219, '['], 'Backslash': [220, '\\'],
    'BracketRight': [221, ']'], 'Quote': [222, "'"]
  };
  for (var i = 0; i < 26; i++) {
    CODE_TO_US['Key' + String.fromCharCode(65 + i)] = [65 + i, String.fromCharCode(97 + i)];
  }
  for (var d = 0; d <= 9; d++) {
    CODE_TO_US['Digit' + d] = [48 + d, String(d)];
  }

  function _normalize(e) {
    if (!(e.ctrlKey || e.metaKey || e.altKey)) return;
    // AltGr combos produce characters, not shortcuts. sdkjs (getAltGr) treats
    // Ctrl+Alt as AltGr, so both forms must pass through untouched.
    if ((e.ctrlKey || e.metaKey) && e.altKey) return;
    if (e.getModifierState && e.getModifierState('AltGraph')) return;
    var mapped = CODE_TO_US[e.code];
    if (!mapped) return;
    // Only rewrite when the layout produced a non-ASCII character; on a Latin
    // layout the event already matches and must not be remapped.
    if (typeof e.key !== 'string' || e.key.length !== 1 || e.key.charCodeAt(0) < 128) return;
    var keyCode = mapped[0];
    var key = mapped[1];
    if (e.shiftKey && keyCode >= 65 && keyCode <= 90) key = key.toUpperCase();
    try {
      Object.defineProperty(e, 'key', { configurable: true, get: function() { return key; } });
      Object.defineProperty(e, 'keyCode', { configurable: true, get: function() { return keyCode; } });
      Object.defineProperty(e, 'which', { configurable: true, get: function() { return keyCode; } });
      e.__eoLayoutNormalized = true;
    } catch (err) {
      window._eoLog('[EO] KeyShim: defineProperty failed: ' + (err.message || err));
    }
  }

  function install(doc) {
    if (!doc || doc.__eoKeyLayoutShimInstalled) return;
    doc.addEventListener('keydown', _normalize, true);
    doc.__eoKeyLayoutShimInstalled = true;
  }

  return { install: install };
})();

function _eoLimitLogText(value, limit) {
  var text = String(value === undefined || value === null ? '' : value);
  return text.length > limit ? text.substring(0, limit) + '...[truncated]' : text;
}

function _eoSafeSource(source) {
  var value = String(source || '').split('#')[0].split('?')[0].replace(/\\/g, '/');
  for (var i = 0; i < 2; i++) {
    var marker = i === 0 ? '/web-apps/' : '/sdkjs/';
    var markerIndex = value.indexOf(marker);
    if (markerIndex !== -1) return value.substring(markerIndex + 1);
  }
  var parts = value.split('/');
  return parts.slice(Math.max(0, parts.length - 2)).join('/');
}

// Keep diagnostics useful without serializing arbitrary SDK objects, which may
// contain document data. Only known error fields and object key names are logged.
function _eoFormatLogValue(value) {
  try {
    if (value === undefined) return 'undefined';
    if (value === null) return 'null';
    if (typeof value !== 'object') return _eoLimitLogText(value, 6000);

    if (Array.isArray(value)) return '[Array length=' + value.length + ']';

    var fields = [];
    var allowed = ['name', 'message', 'errorCode', 'errorDescription', 'level', 'stack'];
    for (var i = 0; i < allowed.length; i++) {
      var key = allowed[i];
      if (value[key] === undefined || value[key] === null || value[key] === '') continue;
      fields.push(key + '=' + _eoLimitLogText(value[key], key === 'stack' ? 6000 : 1000));
    }
    if (fields.length) return fields.join(' ');

    var keys = Object.keys(value).slice(0, 20);
    return '[Object keys=' + keys.join(',') + (Object.keys(value).length > keys.length ? ',...' : '') + ']';
  } catch(e) {
    return '[unprintable diagnostic value]';
  }
}

// A resource that fails to load (<img>, <script>, <link>...) fires a plain
// Event named "error" at its element; it does not bubble, so a window sees it
// only in the capture phase, with no message, filename or error.
function _eoIsScriptErrorEvent(event) {
  return Boolean(event.message || event.filename || event.error);
}

function _eoIsElementTarget(target) {
  return Boolean(target) && typeof target.tagName === 'string';
}

function _eoDescribeResourceUrl(element) {
  var url = String(element.src || element.href || element.currentSrc || '');
  if (!url) return '(none)';
  var scheme = url.substring(0, 5).toLowerCase();
  if (scheme === 'data:' || scheme === 'blob:') return scheme;
  return _eoSafeSource(url);
}

function _eoDescribeScriptError(event) {
  var error = event.error || {};
  var fields = _eoFormatLogValue({
    name: error.name,
    message: event.message || error.message,
    stack: error.stack
  });
  var source = _eoSafeSource(event.filename || '');
  return fields + ' source=' + source + ':' + (event.lineno || 0) + ':' + (event.colno || 0);
}

function _eoDescribeErrorEvent(event) {
  try {
    if (!event) return 'type=(none)';
    if (_eoIsScriptErrorEvent(event)) return _eoDescribeScriptError(event);

    var target = event.target;
    if (_eoIsElementTarget(target)) {
      return 'resource=' + target.tagName.toLowerCase() + ' src=' + _eoDescribeResourceUrl(target);
    }

    var constructorName = target && target.constructor && target.constructor.name;
    return 'type=' + String(event.type || '(none)') + ' target=' + String(constructorName || '(none)');
  } catch(e) {
    return '[undescribable error event]';
  }
}

window._eoSafeSource = _eoSafeSource;
window._eoDescribeErrorEvent = _eoDescribeErrorEvent;
window._eoFormatLogValue = _eoFormatLogValue;
window._eoLogBuffer = [];
window._eoLog = function() {
  var parts = [];
  for (var i = 0; i < arguments.length; i++) {
    parts.push(_eoFormatLogValue(arguments[i]));
  }
  var msg = '[' + new Date().toISOString() + '] ' + parts.join(' ');
  msg = _eoLimitLogText(msg, 12000);
  console.log(msg);
  window._eoLogBuffer.push(msg);
  if (window._eoLogBuffer.length > 500) window._eoLogBuffer.shift();
  try {
    invoke('js_log', { msg: msg });
  } catch(e) {
    try { window.top.__TAURI__.core.invoke('js_log', { msg: msg }); } catch(e2) {}
  }
};

// ── Open phase marks ──
//
// One log line per phase of a document open, for scripts/measure-open.mjs:
//
//   [OPEN] phase=<name> open=<id> t=<ms> dt=<ms>
//
// t counts from the request and dt from the previous mark, both in whole
// milliseconds of performance.now(). The backend logs its own phases under
// the same id with its own clock (open_phases.rs). The first line of each side
// also carries wall=<ms since the Unix epoch>, which is what places one clock
// on the other.
//
// The phases of the page, in order:
//   request         a file is about to be asked of the backend
//   result          the backend answered with the document
//   fonts           the font cache is settled and the system font list fetched
//   iframe          DocsAPI.DocEditor created the editor iframe
//                   (the editor is created while the backend converts, so
//                   result comes wherever the answer falls among the marks
//                   from fonts on; after doc_request, the editor waited for it)
//   sdk_min         the editor frame has evaluated the min part of sdkjs
//   sdk_all         the editor frame has evaluated the rest of sdkjs
//   app_ready       the editor's onAppReady
//   doc_info        sdkjs has the document's info and asks for its permissions
//   doc_load        the editor UI is set for those permissions (asc_LoadDocument)
//   doc_request     sdkjs asked for the document (LocalStartOpen)
//   doc_decoded     the base64 of the document is decoded into bytes
//   doc_parsed      sdkjs's openDocument returned: the document is read
//   doc_fonts       sdkjs finished loading the fonts of the document
//   doc_images      sdkjs finished loading its images; not marked without images
//   content_ready   sdkjs is about to send asc_onDocumentContentReady
//   ui_ready        every handler of asc_onDocumentContentReady has returned
//   layout          the task that sent it has ended
//   microtasks      the microtasks queued ahead of the language list have run
//   spell_init      the editor UI took the list of spellcheck languages
//   frame           the first animation frame after that task has begun
//   doc_drawn       sdkjs's paint loop has run in that frame
//   document_ready  the editor's onDocumentReady
//
// sdkjs loads the rest of itself while the editor UI starts, so app_ready and
// sdk_all come in either order. sdkjs asks for the document once it has the
// document's info and its font engine, so doc_request comes before doc_load
// when the engine is ready first. From doc_info to spell_init the marks are
// taken inside the editor frame's own tasks (_eoWatchOpenPhases), frame and
// doc_drawn in animation frame callbacks (_eoMarkFirstFrame); the last one
// waits for the message of the editor frame to reach this page.
var _eoOpenPhases = (function() {
  var sequence = 0;
  var current = null;

  function wholeMs(ms) {
    return Math.round(ms);
  }

  // Unique among the opens of every window: the time of the request, and a
  // count for two requests of one page within the same millisecond.
  function nextId(wallMs) {
    sequence += 1;
    return wallMs.toString(36) + '-' + sequence;
  }

  function line(phase, t, dt) {
    return '[OPEN] phase=' + phase + ' open=' + current.id + ' t=' + t + ' dt=' + dt;
  }

  // Starts the marks of an open and returns the id the backend logs under.
  function begin() {
    var wallMs = Date.now();
    current = { id: nextId(wallMs), started: performance.now(), previous: 0, marked: {} };
    current.marked.request = true;
    window._eoLog(line('request', 0, 0) + ' wall=' + wallMs);
    return current.id;
  }

  // Once per open and phase.
  function mark(phase) {
    if (!current) return;
    if (current.marked[phase]) return;
    current.marked[phase] = true;
    var t = wholeMs(performance.now() - current.started);
    var dt = t - current.previous;
    current.previous = t;
    window._eoLog(line(phase, t, dt));
  }

  // After the last mark, or when the open is given up: later marks belong to
  // no open.
  function end() {
    current = null;
  }

  // Whether an open is being marked: from begin() to end().
  function inProgress() {
    return current !== null;
  }

  // Whether the open in progress has marked this phase.
  function has(phase) {
    return current !== null && current.marked[phase] === true;
  }

  return { begin: begin, mark: mark, end: end, inProgress: inProgress, has: has };
})();
window._eoOpenPhases = _eoOpenPhases;

// The first animation frame after an open's layout. A frame runs the page's
// callbacks before the editor frame's, and there sdkjs's paint loop asked for
// its frame a frame earlier (PaintMessageLoop, common/Drawings/WorkEvents.js):
// frame is taken before the turn of that loop, doc_drawn after it.
function _eoMarkFirstFrame(editorWindow) {
  if (typeof window.requestAnimationFrame !== 'function') return;
  window.requestAnimationFrame(function() { _eoOpenPhases.mark('frame'); });
  if (!editorWindow || typeof editorWindow.requestAnimationFrame !== 'function') return;
  editorWindow.requestAnimationFrame(function() { _eoOpenPhases.mark('doc_drawn'); });
}

// The marks of an open that sdkjs's own events give, on the API of the editor
// frame. Only listeners are added.
//
// sdkjs ends its Open action right before it sends asc_onDocumentContentReady,
// so that is where content_ready is taken, ahead of every handler of the
// event. The listener added at that moment is the last of the event's list:
// ui_ready. The microtask queued there runs when the task that sent the event
// ends, before the one that sends the spellcheck languages: layout.
// The font and image actions also run for a paste or a font change, and before
// the document: they count once its bytes are decoded.
//
// The editor UI adds its listener of asc_onGetEditorPermissions when it takes
// the document's info, after this one: doc_info is taken ahead of the work the
// UI does there, which ends with asc_LoadDocument starting the Open action.
function _eoOpenActions() {
  var editorWindow = window.AscDesktopEditor._editorWindow;
  return (editorWindow && editorWindow.Asc && editorWindow.Asc.c_oAscAsyncAction) || null;
}

function _eoWatchOpenPhases(api) {
  if (!api || api.__eoOpenPhasesWatched) return;
  if (typeof api.asc_registerCallback !== 'function') return;
  api.__eoOpenPhasesWatched = true;
  var uiWatched = false;
  api.asc_registerCallback('asc_onGetEditorPermissions', function() {
    _eoOpenPhases.mark('doc_info');
  });
  api.asc_registerCallback('asc_onStartAction', function(type, id) {
    try {
      var actions = _eoOpenActions();
      if (!actions) return;
      if (id === actions['Open']) _eoOpenPhases.mark('doc_load');
    } catch(e) {}
  });
  api.asc_registerCallback('asc_onEndAction', function(type, id) {
    try {
      if (!_eoOpenPhases.has('doc_decoded')) return;
      var actions = _eoOpenActions();
      if (!actions) return;
      if (id === actions['LoadDocumentFonts']) {
        _eoOpenPhases.mark('doc_fonts');
      } else if (id === actions['LoadDocumentImages']) {
        _eoOpenPhases.mark('doc_images');
      } else if (id === actions['Open'] && !_eoOpenPhases.has('content_ready')) {
        _eoOpenPhases.mark('content_ready');
        Promise.resolve().then(function() {
          _eoOpenPhases.mark('layout');
          _eoMarkFirstFrame(window.AscDesktopEditor._editorWindow);
        });
        if (!uiWatched) {
          uiWatched = true;
          api.asc_registerCallback('asc_onDocumentContentReady', function() {
            _eoOpenPhases.mark('ui_ready');
          });
        }
      }
    } catch(e) {}
  });
}

var _isWindows = navigator.platform && navigator.platform.indexOf('Win') !== -1;
var _isMac = navigator.platform && navigator.platform.indexOf('Mac') === 0;
var _isLinux = navigator.platform && navigator.platform.indexOf('Linux') !== -1;
var ASC_PROTO_BASE = _isWindows ? 'http://ascdesktop.localhost/' : 'ascdesktop://';
window._eoAscProtoBase = ASC_PROTO_BASE;

// ── i18n: language detection, UI strings, translation ──

var _SUPPORTED_LANGS = [
  { code: 'ar', nativeName: 'العربية' },
  { code: 'az', nativeName: 'Azərbaycan' },
  { code: 'be', nativeName: 'Беларуская' },
  { code: 'bg', nativeName: 'Български' },
  { code: 'ca', nativeName: 'Català' },
  { code: 'cs', nativeName: 'Čeština' },
  { code: 'da', nativeName: 'Dansk' },
  { code: 'de', nativeName: 'Deutsch' },
  { code: 'el', nativeName: 'Ελληνικά' },
  { code: 'en', nativeName: 'English' },
  { code: 'es', nativeName: 'Español' },
  { code: 'eu', nativeName: 'Euskara' },
  { code: 'fi', nativeName: 'Suomi' },
  { code: 'fr', nativeName: 'Français' },
  { code: 'gl', nativeName: 'Galego' },
  { code: 'he', nativeName: 'עברית' },
  { code: 'hu', nativeName: 'Magyar' },
  { code: 'hy', nativeName: 'Հայերեն' },
  { code: 'id', nativeName: 'Bahasa Indonesia' },
  { code: 'it', nativeName: 'Italiano' },
  { code: 'ja', nativeName: '日本語' },
  { code: 'ko', nativeName: '한국어' },
  { code: 'lo', nativeName: 'ລາວ' },
  { code: 'lv', nativeName: 'Latviešu' },
  { code: 'ms', nativeName: 'Bahasa Melayu' },
  { code: 'nl', nativeName: 'Nederlands' },
  { code: 'no', nativeName: 'Norsk' },
  { code: 'pl', nativeName: 'Polski' },
  { code: 'pt', nativeName: 'Português (Brasil)' },
  { code: 'pt-pt', nativeName: 'Português (Portugal)' },
  { code: 'ro', nativeName: 'Română' },
  { code: 'ru', nativeName: 'Русский' },
  { code: 'si', nativeName: 'සිංහල' },
  { code: 'sk', nativeName: 'Slovenčina' },
  { code: 'sl', nativeName: 'Slovenščina' },
  { code: 'sq', nativeName: 'Shqip' },
  { code: 'sr', nativeName: 'Srpski' },
  { code: 'sr-cyrl', nativeName: 'Српски' },
  { code: 'sv', nativeName: 'Svenska' },
  { code: 'tr', nativeName: 'Türkçe' },
  { code: 'uk', nativeName: 'Українська' },
  { code: 'ur', nativeName: 'اردو' },
  { code: 'vi', nativeName: 'Tiếng Việt' },
  { code: 'zh', nativeName: '简体中文' },
  { code: 'zh-tw', nativeName: '繁體中文' }
];

var _UI_STRINGS = {
  en: {
    editorShortcuts: 'Default editor shortcuts', shortcutNew: 'New (except PDF)',
    shortcutSave: 'Save', shortcutSaveAs: 'Save as', shortcutPrint: 'Quick print',
    shortcutCut: 'Cut', shortcutCopy: 'Copy', shortcutPaste: 'Paste',
    document: 'Document', spreadsheet: 'Spreadsheet', presentation: 'Presentation', markdown: 'Markdown',
    export: 'Export',
    openFile: 'Open file', editPdf: 'Edit PDF', newDocument: 'New document', newSpreadsheet: 'New spreadsheet',
    newPresentation: 'New presentation', unsavedChanges: 'Unsaved changes',
    newFromTemplate: 'New from template…', templates: 'Templates',
    dmabufSetting: 'Hardware acceleration', dmabufAuto: 'Automatic', dmabufOn: 'On', dmabufOff: 'Off',
    dmabufRestart: 'Applies after restarting the app.',
    dmabufEnvSet: 'This app was started with WEBKIT_DISABLE_DMABUF_RENDERER set. That value is used and this setting is ignored.',
    titleBarSetting: 'Title bar', titleBarApp: 'From the app', titleBarSystem: 'From the system', titleBarNone: 'None',
    titleBarRestart: 'Applies after restarting the app.',
    titleBarGnome: 'On GNOME, the window may not move when you drag it with this option.',
    titleBarOverride: 'This app was started with --system-title-bar, --no-title-bar or EURO_OFFICE_LITE_TITLE_BAR. That choice is used and this setting is ignored.',
    openNewWindowFailedMsg: 'The file could not be opened in a new window. The current document has not changed.',
    openElsewhereMsg: 'This file is already open in another window. Use that window to work on it.',
    saveBeforeClose: 'Save changes before closing?', dontSave: 'Don’t save',
    saveError: 'Save error', saveErrorMsg: 'Could not save the file.\n\nTarget format not compatible with this document type.',
    saveDeniedMsg: 'Could not save the file.\n\nYou do not have permission to write there, or the file is read-only.',
    saveElsewhereMsg: 'Could not save the file.\n\nThe file is open in another window. Nothing has been saved.',
    saveMissingImageMsg: 'Could not save the file.\n\nAn image of the document is missing from the app\'s temporary folder. Nothing has been saved.',
    saveLockedMsg: 'Could not save the file.\n\nIt may be open in another program.',
    saveNoSpaceMsg: 'Could not save the file.\n\nThere is not enough free space on the disk.',
    saveConverterMsg: 'Could not save the file.\n\nThe converter stopped before it finished. Try again.',
    pdfFontsErrorMsg: 'The PDF could not be created because the app could not prepare its fonts. Try again in a moment. If it keeps failing, restart Euro-Office Lite.',
    printError: 'Print failed', printErrorMsg: 'The document could not be printed. Please try again.',
    printCopiesError: 'For direct printing, enter a whole number of copies from 1 to 999.',
    printSelectionError: 'This selection cannot be printed exactly as requested. Nothing was sent to the printer.',
    printBusy: 'Printing', printBusyMsg: 'This document is already being printed. Finish or cancel that print before starting another.',
    reviewViewSave: 'Final or Original view', reviewViewSaveMsg: 'To use Save As or Export, leave Final or Original view. Select Collaboration > Display Mode > Markup and balloons, then try again.',
    reviewViewNotLeftMsg: 'The document could not be saved because the editor could not exit Final or Original view. The file has not been changed.',
    documents: 'Documents', all: 'All', plainText: 'Plain text', user: 'User', language: 'Language',
    recoveredDocuments: 'Recovered documents', recover: 'Recover', discard: 'Discard', discardAll: 'Discard all',
    recentFiles: 'Recent files', rememberRecent: 'Remember recent files', clearRecent: 'Clear',
    settings: 'Settings', interfaceLanguage: 'Interface language', spellCheck: 'Spell check',
    appearance: 'Appearance', themeDark: 'Dark', themeLight: 'Light',
    documentsFolder: 'Documents folder', templatesFolder: 'Templates folder',
    newFormatSetting: 'Default format for new documents', newFormatOoxml: 'Microsoft Office (OOXML)', newFormatOdf: 'OpenDocument (ODF)',
    newFormatNote: 'New documents, also those from a template, are offered in this format the first time they are saved.',
    chooseFolder: 'Choose…', resetFolder: 'Reset', folderNotSet: 'Not set',
    noRecentFiles: 'No recent files yet', openFailed: 'Could not open file',
    openFailedMsg: 'The file could not be opened. It may have been moved, renamed or deleted.',
    openErrorMsg: 'The file could not be opened. It is not a valid document or it is damaged.',
    createFailedMsg: 'The document could not be created. Please try again.',
    openEmptyMsg: 'The file could not be opened. It is empty.',
    openTextMsg: 'The file could not be opened. Its text cannot be read safely: it is not valid in its encoding, or it has NUL characters, as binary data and some UTF-16 files do. Saving it as UTF-8 in a text editor makes it readable.',
    openTextOutsideBmpMsg: 'The file could not be opened. It has characters, such as emoji, that this version cannot read from a text file on this system without losing them.',
    openConverterMsg: 'The file could not be opened. The converter stopped before it finished. The file may be fine: try again.',
    openOdsLimitMsg: 'This spreadsheet contains too many cells for this computer. Try opening it on a computer with more memory.',
    insertFailedMsg: 'The file could not be compared or merged with this document: it could not be converted.',
    openingFile: 'Opening {name}…', preparingFonts: 'Preparing fonts…', creatingDocument: 'Creating document…',
    removeNoteSeparator: 'Note lines',
    noteSeparator: 'Note lines',
    noteSeparatorConfirm: 'Remove the note separator lines from this document? The lines above footnotes and endnotes are removed from the saved file.',
    noteSeparatorConfirmRestore: 'The separator lines have been removed from this document. Restore them?',
    noteSeparatorSaveFirst: 'Save the document before changing the note separator lines. The change is made in the file on disk.',
    noteSeparatorNoFile: 'Save the document as a .docx file before changing the note separator lines.',
    noteSeparatorNotDocx: 'The note separator lines can only be changed in documents in .docx format.',
    noteSeparatorNoNotes: 'The document does not have footnotes or endnotes yet. Insert a note first: until then the separator is not kept in the file.',
    noteSeparatorAlready: 'The note separator has already been removed from this document.',
    noteSeparatorAlreadyPresent: 'This document already has its note separator lines.',
    noteSeparatorFailed: 'The note separator lines could not be changed.',
    addLanguage: 'Add spell check language…',
    addLanguageTitle: 'Add language',
    languageAdded: 'Installed as {lang}. Open a document to check its spelling.',
    languageAddedRestart: 'Installed as {lang}. Restart Euro-Office Lite to check its spelling: the spell checker loaded its languages when the first document opened.',
    languageExists: 'A {lang} dictionary is already installed. Replace it with the files you chose?',
    languageReplace: 'Replace', languageKeep: 'Cancel',
    languageBusy: 'Another Euro-Office Lite window is installing the {detail} dictionary. Wait for it to finish and try again.',
    languageNotAPair: 'Choose two files: one ending in .aff and one ending in .dic.',
    languageNamesDiffer: 'The two files are for different languages ({detail}). Choose an .aff and a .dic with the same name, for example es_ES.aff and es_ES.dic.',
    languageBadName: 'The file name "{detail}" is not a language code. Rename the files to a code such as fr_FR and try again.',
    languageUnknown: 'The spell checker does not know the language code {detail}. Rename both files to a code it knows, such as fr_FR, and try again.',
    languageNotADictionary: '{detail} is not a hunspell dictionary file. It is empty, a web page or not a text file.',
    languageFailed: 'The dictionary could not be installed: {detail}',
    locateLinkedFile: 'Locate the linked file'
  },
  es: {
    editorShortcuts: 'Atajos predeterminados del editor', shortcutNew: 'Nuevo (excepto PDF)',
    shortcutSave: 'Guardar', shortcutSaveAs: 'Guardar como', shortcutPrint: 'Impresión rápida',
    shortcutCut: 'Cortar', shortcutCopy: 'Copiar', shortcutPaste: 'Pegar',
    document: 'Documento', spreadsheet: 'Hoja de cálculo', presentation: 'Presentación', markdown: 'Markdown',
    export: 'Exportar',
    openFile: 'Abrir archivo', editPdf: 'Editar PDF', newDocument: 'Nuevo documento', newSpreadsheet: 'Nueva hoja de cálculo',
    newPresentation: 'Nueva presentación', unsavedChanges: 'Cambios sin guardar',
    newFromTemplate: 'Nuevo desde plantilla…', templates: 'Plantillas',
    dmabufSetting: 'Aceleración por hardware', dmabufAuto: 'Automático', dmabufOn: 'Activado', dmabufOff: 'Desactivado',
    dmabufRestart: 'Se aplica al reiniciar la aplicación.',
    dmabufEnvSet: 'La aplicación se inició con WEBKIT_DISABLE_DMABUF_RENDERER definida. Se usa ese valor y este ajuste no tiene efecto.',
    titleBarSetting: 'Barra de título', titleBarApp: 'De la aplicación', titleBarSystem: 'Del sistema', titleBarNone: 'Ninguna',
    titleBarRestart: 'Se aplica al reiniciar la aplicación.',
    titleBarGnome: 'En GNOME, con esta opción puede que la ventana no se mueva al arrastrarla.',
    titleBarOverride: 'La aplicación se inició con --system-title-bar, --no-title-bar o EURO_OFFICE_LITE_TITLE_BAR. Se usa esa opción y este ajuste no tiene efecto.',
    openNewWindowFailedMsg: 'No se pudo abrir el archivo en una ventana nueva. El documento actual no ha cambiado.',
    openElsewhereMsg: 'Este archivo ya está abierto en otra ventana. Usa esa ventana para trabajar con él.',
    saveBeforeClose: '¿Desea guardar los cambios antes de cerrar?', dontSave: 'No guardar',
    saveError: 'Error al guardar', saveErrorMsg: 'No se pudo guardar el archivo.\n\nFormato de destino no compatible con este tipo de documento.',
    saveDeniedMsg: 'No se pudo guardar el archivo.\n\nNo tiene permiso para escribir en esa ubicación, o el archivo es de solo lectura.',
    saveElsewhereMsg: 'No se pudo guardar el archivo.\n\nEl archivo está abierto en otra ventana. No se ha guardado nada.',
    saveMissingImageMsg: 'No se pudo guardar el archivo.\n\nFalta una imagen del documento en la carpeta temporal de la aplicación. No se ha guardado nada.',
    saveLockedMsg: 'No se pudo guardar el archivo.\n\nPuede que esté abierto en otro programa.',
    saveNoSpaceMsg: 'No se pudo guardar el archivo.\n\nNo hay espacio libre suficiente en el disco.',
    saveConverterMsg: 'No se pudo guardar el archivo.\n\nEl conversor se detuvo antes de terminar. Inténtelo de nuevo.',
    pdfFontsErrorMsg: 'No se pudo crear el PDF porque la aplicación no pudo preparar sus fuentes. Inténtelo de nuevo en un momento. Si sigue fallando, reinicie Euro-Office Lite.',
    printError: 'Error al imprimir', printErrorMsg: 'No se pudo imprimir el documento. Inténtelo de nuevo.',
    printCopiesError: 'Para imprimir directamente, indique un número entero de copias entre 1 y 999.',
    printSelectionError: 'No se puede imprimir exactamente esta selección. No se envió nada a la impresora.',
    printBusy: 'Imprimiendo', printBusyMsg: 'Este documento ya se está imprimiendo. Termine o cancele esa impresión antes de empezar otra.',
    reviewViewSave: 'Vista Final u Original', reviewViewSaveMsg: 'Para usar «Guardar como» o «Exportar», salga de la vista Final u Original. Seleccione Colaboración > Modo de visualización > Revisiones y globos y vuelva a intentarlo.',
    reviewViewNotLeftMsg: 'No se pudo guardar el documento porque el editor no pudo salir de la vista Final u Original. El archivo no se ha modificado.',
    documents: 'Documentos', all: 'Todos', plainText: 'Texto plano', user: 'Usuario', language: 'Idioma',
    recoveredDocuments: 'Documentos recuperados', recover: 'Recuperar', discard: 'Descartar', discardAll: 'Descartar todo',
    recentFiles: 'Archivos recientes', rememberRecent: 'Recordar archivos recientes', clearRecent: 'Limpiar',
    settings: 'Configuración', interfaceLanguage: 'Idioma de la interfaz', spellCheck: 'Corrector ortográfico', addLanguage: 'Añadir idioma del corrector…',
    appearance: 'Apariencia', themeDark: 'Oscuro', themeLight: 'Claro',
    documentsFolder: 'Carpeta de documentos', templatesFolder: 'Carpeta de plantillas',
    newFormatSetting: 'Formato predeterminado de los documentos nuevos', newFormatOoxml: 'Microsoft Office (OOXML)', newFormatOdf: 'OpenDocument (ODF)',
    newFormatNote: 'Los documentos nuevos, también los creados desde una plantilla, se proponen en este formato la primera vez que se guardan.',
    chooseFolder: 'Elegir…', resetFolder: 'Restablecer', folderNotSet: 'Sin definir',
    noRecentFiles: 'Todavía no hay archivos recientes', openFailed: 'No se pudo abrir el archivo',
    openFailedMsg: 'No se pudo abrir el archivo. Puede que se haya movido, renombrado o eliminado.',
    openErrorMsg: 'No se pudo abrir el archivo. No es un documento válido o está dañado.',
    createFailedMsg: 'No se pudo crear el documento. Vuelve a intentarlo.',
    openEmptyMsg: 'No se pudo abrir el archivo. Está vacío.',
    openTextMsg: 'No se pudo abrir el archivo. Su texto no se puede leer con seguridad: no es válido en su codificación, o tiene caracteres NUL, como los datos binarios y algunos archivos UTF-16. Si lo guarda como UTF-8 en un editor de texto, se podrá leer.',
    openTextOutsideBmpMsg: 'No se pudo abrir el archivo. Tiene caracteres, como emojis, que esta versión no puede leer de un archivo de texto en este sistema sin perderlos.',
    openConverterMsg: 'No se pudo abrir el archivo. El conversor se detuvo antes de terminar. Puede que el archivo esté bien: inténtelo de nuevo.',
    openOdsLimitMsg: 'Esta hoja de cálculo contiene demasiadas celdas para este equipo. Intente abrirla en un equipo con más memoria.',
    insertFailedMsg: 'No se pudo comparar ni combinar el archivo con este documento: no se pudo convertir.',
    openingFile: 'Abriendo {name}…', preparingFonts: 'Preparando fuentes…', creatingDocument: 'Creando documento…',
    removeNoteSeparator: 'Líneas de notas',
    noteSeparator: 'Líneas de notas',
    noteSeparatorConfirm: '¿Quitar las líneas separadoras de notas de este documento? Las líneas que aparecen encima de las notas al pie y de las notas al final se quitan del archivo guardado.',
    noteSeparatorConfirmRestore: 'Las líneas separadoras de notas se quitaron de este documento. ¿Restaurarlas?',
    noteSeparatorSaveFirst: 'Guarde el documento antes de cambiar las líneas separadoras de notas. El cambio se hace en el archivo en disco.',
    noteSeparatorNoFile: 'Guarde el documento en formato .docx antes de cambiar las líneas separadoras de notas.',
    noteSeparatorNotDocx: 'Las líneas separadoras de notas solo se pueden cambiar en documentos con formato .docx.',
    noteSeparatorNoNotes: 'El documento todavía no tiene notas al pie ni notas al final. Inserte una nota primero: hasta entonces el separador no se conserva en el archivo.',
    noteSeparatorAlready: 'El separador de notas ya se había quitado de este documento.',
    noteSeparatorAlreadyPresent: 'Este documento ya tiene sus líneas separadoras de notas.',
    noteSeparatorFailed: 'No se pudieron cambiar las líneas separadoras de notas.',
    addLanguageTitle: 'Añadir idioma',
    languageAdded: 'Instalado como {lang}. Abra un documento para comprobar su ortografía.',
    languageAddedRestart: 'Instalado como {lang}. Reinicie Euro-Office Lite para comprobar su ortografía: el corrector cargó sus idiomas al abrirse el primer documento.',
    languageExists: 'Ya hay un diccionario {lang} instalado. ¿Reemplazarlo por los archivos elegidos?',
    languageReplace: 'Reemplazar', languageKeep: 'Cancelar',
    languageBusy: 'Otra ventana de Euro-Office Lite está instalando el diccionario {detail}. Espere a que termine y vuelva a intentarlo.',
    languageNotAPair: 'Elija dos archivos: uno que termine en .aff y otro que termine en .dic.',
    languageNamesDiffer: 'Los dos archivos son de idiomas distintos ({detail}). Elija un .aff y un .dic con el mismo nombre, por ejemplo es_ES.aff y es_ES.dic.',
    languageBadName: 'El nombre de archivo "{detail}" no es un código de idioma. Cambie el nombre de los archivos a un código como fr_FR e inténtelo de nuevo.',
    languageUnknown: 'El corrector no conoce el código de idioma {detail}. Cambie el nombre de ambos archivos a un código que conozca, como fr_FR, e inténtelo de nuevo.',
    languageNotADictionary: '{detail} no es un archivo de diccionario de hunspell. Está vacío, es una página web o no es un archivo de texto.',
    languageFailed: 'No se pudo instalar el diccionario: {detail}',
    locateLinkedFile: 'Localiza el archivo vinculado'
  },
  fr: {
    editorShortcuts: 'Raccourcis par défaut de l’éditeur', shortcutNew: 'Nouveau (sauf PDF)',
    shortcutSave: 'Enregistrer', shortcutSaveAs: 'Enregistrer sous', shortcutPrint: 'Impression rapide',
    shortcutCut: 'Couper', shortcutCopy: 'Copier', shortcutPaste: 'Coller',
    document: 'Document', spreadsheet: 'Feuille de calcul', presentation: 'Présentation', markdown: 'Markdown',
    export: 'Exporter',
    openFile: 'Ouvrir un fichier', editPdf: 'Modifier un PDF', newDocument: 'Nouveau document', newSpreadsheet: 'Nouvelle feuille de calcul',
    newPresentation: 'Nouvelle présentation', unsavedChanges: 'Modifications non enregistrées',
    newFromTemplate: 'Nouveau à partir d\'un modèle…', templates: 'Modèles',
    dmabufSetting: 'Accélération matérielle', dmabufAuto: 'Automatique', dmabufOn: 'Activée', dmabufOff: 'Désactivée',
    dmabufRestart: 'Prend effet après le redémarrage de l\'application.',
    dmabufEnvSet: 'L\'application a été lancée avec WEBKIT_DISABLE_DMABUF_RENDERER défini. Cette valeur est utilisée et ce réglage est ignoré.',
    titleBarSetting: 'Barre de titre', titleBarApp: 'De l\'application', titleBarSystem: 'Du système', titleBarNone: 'Aucune',
    titleBarRestart: 'Prend effet après le redémarrage de l\'application.',
    titleBarGnome: 'Sous GNOME, avec cette option, la fenêtre peut ne pas se déplacer quand on la fait glisser.',
    titleBarOverride: 'L\'application a été lancée avec --system-title-bar, --no-title-bar ou EURO_OFFICE_LITE_TITLE_BAR. Ce choix est utilisé et ce réglage est ignoré.',
    openNewWindowFailedMsg: 'Impossible d\'ouvrir le fichier dans une nouvelle fenêtre. Le document actuel n\'a pas changé.',
    openElsewhereMsg: 'Ce fichier est déjà ouvert dans une autre fenêtre. Utilisez l\'autre fenêtre pour y travailler.',
    saveBeforeClose: 'Enregistrer les modifications avant de fermer ?', dontSave: 'Ne pas enregistrer',
    saveError: 'Erreur de sauvegarde', saveErrorMsg: 'Impossible d\'enregistrer le fichier.\n\nFormat de destination incompatible avec ce type de document.',
    saveDeniedMsg: 'Impossible d\'enregistrer le fichier.\n\nVous n\'avez pas l\'autorisation d\'écrire à cet emplacement, ou le fichier est en lecture seule.',
    saveElsewhereMsg: 'Impossible d\'enregistrer le fichier.\n\nLe fichier est ouvert dans une autre fenêtre. Rien n\'a été enregistré.',
    saveMissingImageMsg: 'Impossible d\'enregistrer le fichier.\n\nUne image du document manque dans le dossier temporaire de l\'application. Rien n\'a été enregistré.',
    saveLockedMsg: 'Impossible d\'enregistrer le fichier.\n\nIl est peut-être ouvert dans un autre programme.',
    saveNoSpaceMsg: 'Impossible d\'enregistrer le fichier.\n\nIl n\'y a pas assez d\'espace libre sur le disque.',
    saveConverterMsg: 'Impossible d\'enregistrer le fichier.\n\nLe convertisseur s\'est arrêté avant d\'avoir terminé. Réessayez.',
    pdfFontsErrorMsg: 'Impossible de créer le PDF, car l\'application n\'a pas pu préparer ses polices. Réessayez dans un instant. Si le problème persiste, redémarrez Euro-Office Lite.',
    printError: 'Échec de l\'impression', printErrorMsg: 'Impossible d\'imprimer le document. Veuillez réessayer.',
    printCopiesError: 'En impression directe, saisissez un nombre entier de copies entre 1 et 999.',
    printSelectionError: 'Impossible d’imprimer exactement cette sélection. Rien n’a été envoyé à l’imprimante.',
    printBusy: 'Impression en cours', printBusyMsg: 'Ce document est déjà en cours d\'impression. Terminez ou annulez cette impression avant d\'en lancer une autre.',
    reviewViewSave: 'Affichage Final ou Original', reviewViewSaveMsg: 'Pour utiliser « Enregistrer sous » ou « Exporter », quittez l\'affichage Final ou Original. Sélectionnez Collaboration > Mode d\'affichage > Balisage et bulles, puis réessayez.',
    reviewViewNotLeftMsg: 'Le document n\'a pas pu être enregistré, car l\'éditeur n\'a pas pu quitter l\'affichage Final ou Original. Le fichier n\'a pas été modifié.',
    documents: 'Documents', all: 'Tous', plainText: 'Texte brut', user: 'Utilisateur', language: 'Langue',
    recoveredDocuments: 'Documents récupérés', recover: 'Récupérer', discard: 'Abandonner', discardAll: 'Tout abandonner',
    recentFiles: 'Fichiers récents', rememberRecent: 'Mémoriser les fichiers récents', clearRecent: 'Effacer',
    settings: 'Paramètres', interfaceLanguage: 'Langue de l\'interface', spellCheck: 'Vérification orthographique', addLanguage: 'Ajouter une langue de vérification…',
    appearance: 'Apparence', themeDark: 'Sombre', themeLight: 'Clair',
    documentsFolder: 'Dossier des documents', templatesFolder: 'Dossier des modèles',
    newFormatSetting: 'Format par défaut des nouveaux documents', newFormatOoxml: 'Microsoft Office (OOXML)', newFormatOdf: 'OpenDocument (ODF)',
    newFormatNote: 'Les nouveaux documents, y compris ceux créés à partir d\'un modèle, sont proposés dans ce format au premier enregistrement.',
    chooseFolder: 'Choisir…', resetFolder: 'Réinitialiser', folderNotSet: 'Non défini',
    noRecentFiles: 'Aucun fichier récent pour le moment', openFailed: 'Impossible d\'ouvrir le fichier',
    openFailedMsg: 'Impossible d\'ouvrir le fichier. Il a peut-être été déplacé, renommé ou supprimé.',
    openErrorMsg: 'Impossible d\'ouvrir le fichier. Ce n\'est pas un document valide ou il est endommagé.',
    createFailedMsg: 'Impossible de créer le document. Réessayez.',
    openEmptyMsg: 'Impossible d\'ouvrir le fichier. Il est vide.',
    openTextMsg: 'Impossible d\'ouvrir le fichier. Son texte ne peut pas être lu en toute sécurité : il n\'est pas valide dans son encodage, ou il contient des caractères NUL, comme les données binaires et certains fichiers UTF-16. L\'enregistrer en UTF-8 dans un éditeur de texte le rend lisible.',
    openTextOutsideBmpMsg: 'Impossible d\'ouvrir le fichier. Il contient des caractères, comme des émojis, que cette version ne peut pas lire depuis un fichier texte sur ce système sans les perdre.',
    openConverterMsg: 'Impossible d\'ouvrir le fichier. Le convertisseur s\'est arrêté avant d\'avoir terminé. Le fichier est peut-être intact : réessayez.',
    openOdsLimitMsg: 'Cette feuille de calcul contient trop de cellules pour cet ordinateur. Essayez de l’ouvrir sur un ordinateur disposant de plus de mémoire.',
    insertFailedMsg: 'Impossible de comparer ou de fusionner le fichier avec ce document : il n\'a pas pu être converti.',
    openingFile: 'Ouverture de {name}…', preparingFonts: 'Préparation des polices…', creatingDocument: 'Création du document…',
    removeNoteSeparator: 'Lignes de notes',
    noteSeparator: 'Lignes de notes',
    noteSeparatorConfirm: 'Supprimer les lignes de séparation des notes de ce document ? Les lignes situées au-dessus des notes de bas de page et des notes de fin sont supprimées du fichier enregistré.',
    noteSeparatorConfirmRestore: 'Les lignes de séparation des notes ont été supprimées de ce document. Les rétablir ?',
    noteSeparatorSaveFirst: 'Enregistrez le document avant de modifier les lignes de séparation des notes. La modification est effectuée dans le fichier sur le disque.',
    noteSeparatorNoFile: 'Enregistrez le document au format .docx avant de modifier les lignes de séparation des notes.',
    noteSeparatorNotDocx: 'Les lignes de séparation des notes ne peuvent être modifiées que dans les documents au format .docx.',
    noteSeparatorNoNotes: 'Le document ne contient pas encore de notes de bas de page ni de notes de fin. Insérez d\'abord une note : jusque-là, le séparateur n\'est pas conservé dans le fichier.',
    noteSeparatorAlready: 'Le séparateur de notes a déjà été supprimé de ce document.',
    noteSeparatorAlreadyPresent: 'Ce document possède déjà ses lignes de séparation des notes.',
    noteSeparatorFailed: 'Impossible de modifier les lignes de séparation des notes.',
    addLanguageTitle: 'Ajouter une langue',
    languageAdded: 'Installé en tant que {lang}. Ouvrez un document pour vérifier son orthographe.',
    languageAddedRestart: 'Installé en tant que {lang}. Redémarrez Euro-Office Lite pour vérifier son orthographe : le correcteur orthographique a chargé ses langues à l\'ouverture du premier document.',
    languageExists: 'Un dictionnaire {lang} est déjà installé. Le remplacer par les fichiers choisis ?',
    languageReplace: 'Remplacer', languageKeep: 'Annuler',
    languageBusy: 'Une autre fenêtre d\'Euro-Office Lite est en train d\'installer le dictionnaire {detail}. Attendez qu\'elle ait terminé, puis réessayez.',
    languageNotAPair: 'Choisissez deux fichiers : un se terminant par .aff et un se terminant par .dic.',
    languageNamesDiffer: 'Les deux fichiers correspondent à des langues différentes ({detail}). Choisissez un fichier .aff et un fichier .dic portant le même nom, par exemple es_ES.aff et es_ES.dic.',
    languageBadName: 'Le nom de fichier « {detail} » n\'est pas un code de langue. Renommez les fichiers avec un code tel que fr_FR, puis réessayez.',
    languageUnknown: 'Le correcteur orthographique ne connaît pas le code de langue {detail}. Renommez les deux fichiers avec un code qu\'il connaît, tel que fr_FR, puis réessayez.',
    languageNotADictionary: '{detail} n\'est pas un fichier de dictionnaire hunspell. Il est vide, c\'est une page web ou ce n\'est pas un fichier texte.',
    languageFailed: 'Le dictionnaire n\'a pas pu être installé : {detail}',
    locateLinkedFile: 'Localiser le fichier lié'
  },
  de: {
    editorShortcuts: 'Standardtastenkürzel im Editor', shortcutNew: 'Neu (außer PDF)',
    shortcutSave: 'Speichern', shortcutSaveAs: 'Speichern unter', shortcutPrint: 'Schnelldruck',
    shortcutCut: 'Ausschneiden', shortcutCopy: 'Kopieren', shortcutPaste: 'Einfügen',
    document: 'Dokument', spreadsheet: 'Tabelle', presentation: 'Präsentation', markdown: 'Markdown',
    export: 'Exportieren',
    openFile: 'Datei öffnen', editPdf: 'PDF bearbeiten', newDocument: 'Neues Dokument', newSpreadsheet: 'Neue Tabelle',
    newPresentation: 'Neue Präsentation', unsavedChanges: 'Ungespeicherte Änderungen',
    newFromTemplate: 'Neu aus Vorlage…', templates: 'Vorlagen',
    dmabufSetting: 'Hardwarebeschleunigung', dmabufAuto: 'Automatisch', dmabufOn: 'Ein', dmabufOff: 'Aus',
    dmabufRestart: 'Wird nach einem Neustart der App wirksam.',
    dmabufEnvSet: 'Die App wurde mit gesetzter Variable WEBKIT_DISABLE_DMABUF_RENDERER gestartet. Dieser Wert gilt, diese Einstellung hat keine Wirkung.',
    titleBarSetting: 'Titelleiste', titleBarApp: 'Von der App', titleBarSystem: 'Vom System', titleBarNone: 'Keine',
    titleBarRestart: 'Wird nach einem Neustart der App wirksam.',
    titleBarGnome: 'Unter GNOME lässt sich das Fenster mit dieser Option möglicherweise nicht durch Ziehen verschieben.',
    titleBarOverride: 'Die App wurde mit --system-title-bar, --no-title-bar oder EURO_OFFICE_LITE_TITLE_BAR gestartet. Diese Wahl gilt, diese Einstellung hat keine Wirkung.',
    openNewWindowFailedMsg: 'Die Datei konnte nicht in einem neuen Fenster geöffnet werden. Das aktuelle Dokument ist unverändert.',
    openElsewhereMsg: 'Diese Datei ist bereits in einem anderen Fenster geöffnet. Bearbeiten Sie sie im anderen Fenster.',
    saveBeforeClose: 'Änderungen vor dem Schließen speichern?', dontSave: 'Nicht speichern',
    saveError: 'Speicherfehler', saveErrorMsg: 'Die Datei konnte nicht gespeichert werden.\n\nZielformat nicht kompatibel mit diesem Dokumenttyp.',
    saveDeniedMsg: 'Die Datei konnte nicht gespeichert werden.\n\nSie haben keine Schreibberechtigung für diesen Ort, oder die Datei ist schreibgeschützt.',
    saveElsewhereMsg: 'Die Datei konnte nicht gespeichert werden.\n\nDie Datei ist in einem anderen Fenster geöffnet. Es wurde nichts gespeichert.',
    saveMissingImageMsg: 'Die Datei konnte nicht gespeichert werden.\n\nEin Bild des Dokuments fehlt im temporären Ordner der Anwendung. Es wurde nichts gespeichert.',
    saveLockedMsg: 'Die Datei konnte nicht gespeichert werden.\n\nSie ist möglicherweise in einem anderen Programm geöffnet.',
    saveNoSpaceMsg: 'Die Datei konnte nicht gespeichert werden.\n\nAuf dem Datenträger ist nicht genügend freier Speicherplatz vorhanden.',
    saveConverterMsg: 'Die Datei konnte nicht gespeichert werden.\n\nDer Konverter wurde beendet, bevor er fertig war. Versuchen Sie es erneut.',
    pdfFontsErrorMsg: 'Das PDF konnte nicht erstellt werden, weil die App ihre Schriftarten nicht vorbereiten konnte. Versuchen Sie es gleich noch einmal. Wenn der Fehler weiterhin auftritt, starten Sie Euro-Office Lite neu.',
    printError: 'Druckfehler', printErrorMsg: 'Das Dokument konnte nicht gedruckt werden. Bitte versuchen Sie es erneut.',
    printCopiesError: 'Geben Sie für den Direktdruck eine ganze Kopienanzahl von 1 bis 999 ein.',
    printSelectionError: 'Diese Auswahl kann nicht exakt gedruckt werden. Es wurde nichts an den Drucker gesendet.',
    printBusy: 'Druckvorgang läuft', printBusyMsg: 'Dieses Dokument wird bereits gedruckt. Schließen Sie diesen Druckvorgang ab oder brechen Sie ihn ab, bevor Sie einen weiteren starten.',
    reviewViewSave: 'Ansicht Endgültig oder Original', reviewViewSaveMsg: 'Um „Speichern als“ oder „Exportieren“ zu verwenden, verlassen Sie die Ansicht Endgültig oder Original. Wählen Sie Zusammenarbeit > Anzeigemodus > Markup und Sprechblasen und versuchen Sie es erneut.',
    reviewViewNotLeftMsg: 'Das Dokument konnte nicht gespeichert werden, weil der Editor die Ansicht Endgültig oder Original nicht verlassen konnte. Die Datei wurde nicht geändert.',
    documents: 'Dokumente', all: 'Alle', plainText: 'Nur Text', user: 'Benutzer', language: 'Sprache',
    recoveredDocuments: 'Wiederhergestellte Dokumente', recover: 'Wiederherstellen', discard: 'Verwerfen', discardAll: 'Alle verwerfen',
    recentFiles: 'Zuletzt verwendete Dateien', rememberRecent: 'Zuletzt verwendete Dateien merken', clearRecent: 'Leeren',
    settings: 'Einstellungen', interfaceLanguage: 'Sprache der Benutzeroberfläche', spellCheck: 'Rechtschreibprüfung', addLanguage: 'Sprache für die Rechtschreibprüfung hinzufügen…',
    appearance: 'Darstellung', themeDark: 'Dunkel', themeLight: 'Hell',
    documentsFolder: 'Ordner für Dokumente', templatesFolder: 'Ordner für Vorlagen',
    newFormatSetting: 'Standardformat für neue Dokumente', newFormatOoxml: 'Microsoft Office (OOXML)', newFormatOdf: 'OpenDocument (ODF)',
    newFormatNote: 'Neue Dokumente, auch die aus einer Vorlage, werden beim ersten Speichern in diesem Format vorgeschlagen.',
    chooseFolder: 'Auswählen…', resetFolder: 'Zurücksetzen', folderNotSet: 'Nicht festgelegt',
    noRecentFiles: 'Noch keine zuletzt verwendeten Dateien', openFailed: 'Datei konnte nicht geöffnet werden',
    openFailedMsg: 'Die Datei konnte nicht geöffnet werden. Möglicherweise wurde sie verschoben, umbenannt oder gelöscht.',
    openErrorMsg: 'Die Datei konnte nicht geöffnet werden. Sie ist kein gültiges Dokument oder sie ist beschädigt.',
    createFailedMsg: 'Das Dokument konnte nicht erstellt werden. Bitte erneut versuchen.',
    openEmptyMsg: 'Die Datei konnte nicht geöffnet werden. Sie ist leer.',
    openTextMsg: 'Die Datei konnte nicht geöffnet werden. Ihr Text kann nicht sicher gelesen werden: Er ist in seiner Kodierung nicht gültig oder enthält NUL-Zeichen, wie Binärdaten und manche UTF-16-Dateien. Wenn Sie die Datei in einem Texteditor als UTF-8 speichern, wird sie lesbar.',
    openTextOutsideBmpMsg: 'Die Datei konnte nicht geöffnet werden. Sie enthält Zeichen, etwa Emojis, die diese Version auf diesem System nicht aus einer Textdatei lesen kann, ohne sie zu verlieren.',
    openConverterMsg: 'Die Datei konnte nicht geöffnet werden. Der Konverter wurde beendet, bevor er fertig war. Die Datei ist möglicherweise in Ordnung: Versuchen Sie es erneut.',
    openOdsLimitMsg: 'Diese Tabelle enthält zu viele Zellen für diesen Computer. Versuchen Sie, sie auf einem Computer mit mehr Arbeitsspeicher zu öffnen.',
    insertFailedMsg: 'Die Datei konnte nicht mit diesem Dokument verglichen oder zusammengeführt werden: Sie konnte nicht konvertiert werden.',
    openingFile: '{name} wird geöffnet…', preparingFonts: 'Schriftarten werden vorbereitet…', creatingDocument: 'Dokument wird erstellt…',
    removeNoteSeparator: 'Trennlinien',
    noteSeparator: 'Trennlinien',
    noteSeparatorConfirm: 'Die Trennlinien der Fuß- und Endnoten aus diesem Dokument entfernen? Die Linien über den Fuß- und Endnoten werden aus der gespeicherten Datei entfernt.',
    noteSeparatorConfirmRestore: 'Die Trennlinien der Fuß- und Endnoten wurden aus diesem Dokument entfernt. Sollen sie wiederhergestellt werden?',
    noteSeparatorSaveFirst: 'Speichern Sie das Dokument, bevor Sie die Trennlinien der Fuß- und Endnoten ändern. Die Änderung erfolgt in der Datei auf dem Datenträger.',
    noteSeparatorNoFile: 'Speichern Sie das Dokument im Format .docx, bevor Sie die Trennlinien der Fuß- und Endnoten ändern.',
    noteSeparatorNotDocx: 'Die Trennlinien der Fuß- und Endnoten können nur in Dokumenten im Format .docx geändert werden.',
    noteSeparatorNoNotes: 'Das Dokument enthält noch keine Fuß- oder Endnoten. Fügen Sie zuerst eine Fußnote oder Endnote ein: bis dahin wird die Trennlinie nicht in der Datei gespeichert.',
    noteSeparatorAlready: 'Die Fuß-/Endnotentrennlinie wurde aus diesem Dokument bereits entfernt.',
    noteSeparatorAlreadyPresent: 'Dieses Dokument enthält die Trennlinien der Fuß- und Endnoten bereits.',
    noteSeparatorFailed: 'Die Trennlinien der Fuß- und Endnoten konnten nicht geändert werden.',
    addLanguageTitle: 'Sprache hinzufügen',
    languageAdded: 'Als {lang} installiert. Öffnen Sie ein Dokument, um die Rechtschreibung zu prüfen.',
    languageAddedRestart: 'Als {lang} installiert. Starten Sie Euro-Office Lite neu, um die Rechtschreibung zu prüfen: Die Rechtschreibprüfung hat ihre Sprachen beim Öffnen des ersten Dokuments geladen.',
    languageExists: 'Ein {lang}-Wörterbuch ist bereits installiert. Durch die gewählten Dateien ersetzen?',
    languageReplace: 'Ersetzen', languageKeep: 'Abbrechen',
    languageBusy: 'Ein anderes Euro-Office-Lite-Fenster installiert gerade das Wörterbuch {detail}. Warten Sie, bis es fertig ist, und versuchen Sie es erneut.',
    languageNotAPair: 'Wählen Sie zwei Dateien: eine mit der Endung .aff und eine mit der Endung .dic.',
    languageNamesDiffer: 'Die beiden Dateien gehören zu verschiedenen Sprachen ({detail}). Wählen Sie eine .aff- und eine .dic-Datei mit demselben Namen, zum Beispiel es_ES.aff und es_ES.dic.',
    languageBadName: 'Der Dateiname „{detail}“ ist kein Sprachcode. Benennen Sie die Dateien in einen Code wie fr_FR um und versuchen Sie es erneut.',
    languageUnknown: 'Die Rechtschreibprüfung kennt den Sprachcode {detail} nicht. Benennen Sie beide Dateien in einen ihr bekannten Code um, zum Beispiel fr_FR, und versuchen Sie es erneut.',
    languageNotADictionary: '{detail} ist keine Hunspell-Wörterbuchdatei. Sie ist leer, eine Webseite oder keine Textdatei.',
    languageFailed: 'Das Wörterbuch konnte nicht installiert werden: {detail}',
    locateLinkedFile: 'Verknüpfte Datei suchen'
  },
  it: {
    editorShortcuts: 'Scorciatoie predefinite dell’editor', shortcutNew: 'Nuovo (tranne PDF)',
    shortcutSave: 'Salva', shortcutSaveAs: 'Salva con nome', shortcutPrint: 'Stampa rapida',
    shortcutCut: 'Taglia', shortcutCopy: 'Copia', shortcutPaste: 'Incolla',
    document: 'Documento', spreadsheet: 'Foglio di calcolo', presentation: 'Presentazione', markdown: 'Markdown',
    export: 'Esporta',
    openFile: 'Apri file', editPdf: 'Modifica PDF', newDocument: 'Nuovo documento', newSpreadsheet: 'Nuovo foglio di calcolo',
    newPresentation: 'Nuova presentazione', unsavedChanges: 'Modifiche non salvate',
    newFromTemplate: 'Nuovo da modello…', templates: 'Modelli',
    dmabufSetting: 'Accelerazione hardware', dmabufAuto: 'Automatica', dmabufOn: 'Attiva', dmabufOff: 'Disattiva',
    dmabufRestart: 'Si applica dopo il riavvio dell\'app.',
    dmabufEnvSet: 'L\'app è stata avviata con WEBKIT_DISABLE_DMABUF_RENDERER impostata. Si usa quel valore e questa impostazione non ha effetto.',
    titleBarSetting: 'Barra del titolo', titleBarApp: 'Dell\'app', titleBarSystem: 'Del sistema', titleBarNone: 'Nessuna',
    titleBarRestart: 'Si applica dopo il riavvio dell\'app.',
    titleBarGnome: 'Su GNOME, con questa opzione la finestra potrebbe non spostarsi quando la si trascina.',
    titleBarOverride: 'L\'app è stata avviata con --system-title-bar, --no-title-bar o EURO_OFFICE_LITE_TITLE_BAR. Si usa quella scelta e questa impostazione non ha effetto.',
    openNewWindowFailedMsg: 'Impossibile aprire il file in una nuova finestra. Il documento attuale non è cambiato.',
    openElsewhereMsg: 'Questo file è già aperto in un\'altra finestra. Usa quella finestra per lavorarci.',
    saveBeforeClose: 'Salvare le modifiche prima di chiudere?', dontSave: 'Non salvare',
    saveError: 'Errore di salvataggio', saveErrorMsg: 'Impossibile salvare il file.\n\nFormato di destinazione non compatibile con questo tipo di documento.',
    saveDeniedMsg: 'Impossibile salvare il file.\n\nNon si dispone dell\'autorizzazione a scrivere in questa posizione, oppure il file è di sola lettura.',
    saveElsewhereMsg: 'Impossibile salvare il file.\n\nIl file è aperto in un\'altra finestra. Non è stato salvato nulla.',
    saveMissingImageMsg: 'Impossibile salvare il file.\n\nManca un\'immagine del documento nella cartella temporanea dell\'applicazione. Non è stato salvato nulla.',
    saveLockedMsg: 'Impossibile salvare il file.\n\nPotrebbe essere aperto in un altro programma.',
    saveNoSpaceMsg: 'Impossibile salvare il file.\n\nLo spazio libero sul disco non è sufficiente.',
    saveConverterMsg: 'Impossibile salvare il file.\n\nIl convertitore si è interrotto prima di terminare. Riprova.',
    pdfFontsErrorMsg: 'Impossibile creare il PDF perché l\'app non è riuscita a preparare i suoi caratteri. Riprova tra un momento. Se il problema persiste, riavvia Euro-Office Lite.',
    printError: 'Errore di stampa', printErrorMsg: 'Impossibile stampare il documento. Riprova.',
    printCopiesError: 'Per la stampa diretta, inserisci un numero intero di copie da 1 a 999.',
    printSelectionError: 'Impossibile stampare esattamente questa selezione. Non è stato inviato nulla alla stampante.',
    printBusy: 'Stampa in corso', printBusyMsg: 'Questo documento è già in stampa. Completa o annulla quella stampa prima di avviarne un\'altra.',
    reviewViewSave: 'Vista Finale o Originale', reviewViewSaveMsg: 'Per usare «Salva come» o «Esporta», esci dalla vista Finale o Originale. Seleziona Collaborazione > Modalità visiva > Marcature e fumetti e riprova.',
    reviewViewNotLeftMsg: 'Impossibile salvare il documento perché l\'editor non è riuscito a uscire dalla vista Finale o Originale. Il file non è stato modificato.',
    documents: 'Documenti', all: 'Tutti', plainText: 'Testo normale', user: 'Utente', language: 'Lingua',
    recoveredDocuments: 'Documenti recuperati', recover: 'Recupera', discard: 'Scarta', discardAll: 'Scarta tutto',
    recentFiles: 'File recenti', rememberRecent: 'Ricorda i file recenti', clearRecent: 'Cancella',
    settings: 'Impostazioni', interfaceLanguage: 'Lingua dell\'interfaccia', spellCheck: 'Controllo ortografico', addLanguage: 'Aggiungi lingua di controllo ortografico…',
    appearance: 'Aspetto', themeDark: 'Scuro', themeLight: 'Chiaro',
    documentsFolder: 'Cartella dei documenti', templatesFolder: 'Cartella dei modelli',
    newFormatSetting: 'Formato predefinito dei nuovi documenti', newFormatOoxml: 'Microsoft Office (OOXML)', newFormatOdf: 'OpenDocument (ODF)',
    newFormatNote: 'I nuovi documenti, anche quelli creati da un modello, vengono proposti in questo formato al primo salvataggio.',
    chooseFolder: 'Scegli…', resetFolder: 'Ripristina', folderNotSet: 'Non impostata',
    noRecentFiles: 'Nessun file recente', openFailed: 'Impossibile aprire il file',
    openFailedMsg: 'Impossibile aprire il file. Potrebbe essere stato spostato, rinominato o eliminato.',
    openErrorMsg: 'Impossibile aprire il file. Non è un documento valido oppure è danneggiato.',
    createFailedMsg: 'Impossibile creare il documento. Riprova.',
    openEmptyMsg: 'Impossibile aprire il file. È vuoto.',
    openTextMsg: 'Impossibile aprire il file. Il suo testo non può essere letto in modo sicuro: non è valido nella sua codifica, oppure contiene caratteri NUL, come i dati binari e alcuni file UTF-16. Salvandolo come UTF-8 in un editor di testo diventa leggibile.',
    openTextOutsideBmpMsg: 'Impossibile aprire il file. Contiene caratteri, come le emoji, che questa versione non può leggere da un file di testo su questo sistema senza perderli.',
    openConverterMsg: 'Impossibile aprire il file. Il convertitore si è interrotto prima di terminare. Il file potrebbe essere integro: riprova.',
    openOdsLimitMsg: 'Questo foglio di calcolo contiene troppe celle per questo computer. Prova ad aprirlo su un computer con più memoria.',
    insertFailedMsg: 'Impossibile confrontare o unire il file con questo documento: non è stato possibile convertirlo.',
    openingFile: 'Apertura di {name}…', preparingFonts: 'Preparazione dei caratteri…', creatingDocument: 'Creazione del documento…',
    removeNoteSeparator: 'Linee delle note',
    noteSeparator: 'Linee delle note',
    noteSeparatorConfirm: 'Rimuovere le linee di separazione delle note da questo documento? Le linee sopra le note a piè di pagina e le note di chiusura vengono rimosse dal file salvato.',
    noteSeparatorConfirmRestore: 'Le linee di separazione delle note sono state rimosse da questo documento. Ripristinarle?',
    noteSeparatorSaveFirst: 'Salvare il documento prima di modificare le linee di separazione delle note. La modifica viene effettuata nel file su disco.',
    noteSeparatorNoFile: 'Salvare il documento in formato .docx prima di modificare le linee di separazione delle note.',
    noteSeparatorNotDocx: 'Le linee di separazione delle note possono essere modificate solo nei documenti in formato .docx.',
    noteSeparatorNoNotes: 'Il documento non ha ancora note a piè di pagina né note di chiusura. Inserire prima una nota: fino ad allora il separatore non viene conservato nel file.',
    noteSeparatorAlready: 'Il separatore delle note è già stato rimosso da questo documento.',
    noteSeparatorAlreadyPresent: 'Questo documento ha già le linee di separazione delle note.',
    noteSeparatorFailed: 'Impossibile modificare le linee di separazione delle note.',
    addLanguageTitle: 'Aggiungi lingua',
    languageAdded: 'Installato come {lang}. Apri un documento per controllarne l\'ortografia.',
    languageAddedRestart: 'Installato come {lang}. Riavvia Euro-Office Lite per controllarne l\'ortografia: il correttore ha caricato le sue lingue all\'apertura del primo documento.',
    languageExists: 'Un dizionario {lang} è già installato. Sostituirlo con i file scelti?',
    languageReplace: 'Sostituisci', languageKeep: 'Annulla',
    languageBusy: 'Un\'altra finestra di Euro-Office Lite sta installando il dizionario {detail}. Attendi che finisca e riprova.',
    languageNotAPair: 'Scegli due file: uno che termina con .aff e uno che termina con .dic.',
    languageNamesDiffer: 'I due file sono per lingue diverse ({detail}). Scegli un file .aff e un file .dic con lo stesso nome, per esempio es_ES.aff ed es_ES.dic.',
    languageBadName: 'Il nome file "{detail}" non è un codice lingua. Rinomina i file con un codice come fr_FR e riprova.',
    languageUnknown: 'Il correttore ortografico non conosce il codice lingua {detail}. Rinomina entrambi i file con un codice che conosce, come fr_FR, e riprova.',
    languageNotADictionary: '{detail} non è un file di dizionario hunspell. È vuoto, è una pagina web oppure non è un file di testo.',
    languageFailed: 'Impossibile installare il dizionario: {detail}',
    locateLinkedFile: 'Individua il file collegato'
  },
  pt: {
    editorShortcuts: 'Atalhos predefinidos do editor', shortcutNew: 'Novo (exceto PDF)',
    shortcutSave: 'Salvar', shortcutSaveAs: 'Salvar como', shortcutPrint: 'Impressão rápida',
    shortcutCut: 'Recortar', shortcutCopy: 'Copiar', shortcutPaste: 'Colar',
    document: 'Documento', spreadsheet: 'Planilha', presentation: 'Apresentação', markdown: 'Markdown',
    export: 'Exportar',
    openFile: 'Abrir arquivo', editPdf: 'Editar PDF', newDocument: 'Novo documento', newSpreadsheet: 'Nova planilha',
    newPresentation: 'Nova apresentação', unsavedChanges: 'Alterações não salvas',
    newFromTemplate: 'Novo a partir de modelo…', templates: 'Modelos',
    dmabufSetting: 'Aceleração por hardware', dmabufAuto: 'Automático', dmabufOn: 'Ativado', dmabufOff: 'Desativado',
    dmabufRestart: 'Aplica-se depois de reiniciar a aplicação.',
    dmabufEnvSet: 'A aplicação foi iniciada com WEBKIT_DISABLE_DMABUF_RENDERER definido. Esse valor é usado e esta definição não tem efeito.',
    titleBarSetting: 'Barra de título', titleBarApp: 'Da aplicação', titleBarSystem: 'Do sistema', titleBarNone: 'Nenhuma',
    titleBarRestart: 'Aplica-se depois de reiniciar a aplicação.',
    titleBarGnome: 'No GNOME, com esta opção a janela pode não se mover ao ser arrastada.',
    titleBarOverride: 'A aplicação foi iniciada com --system-title-bar, --no-title-bar ou EURO_OFFICE_LITE_TITLE_BAR. Essa opção é usada e esta definição não tem efeito.',
    openNewWindowFailedMsg: 'Não foi possível abrir o arquivo em uma nova janela. O documento atual não foi alterado.',
    openElsewhereMsg: 'Este arquivo já está aberto em outra janela. Use essa janela para trabalhar nele.',
    saveBeforeClose: 'Salvar as alterações antes de fechar?', dontSave: 'Não salvar',
    saveError: 'Erro ao salvar', saveErrorMsg: 'Não foi possível salvar o arquivo.\n\nFormato de destino não compatível com este tipo de documento.',
    saveDeniedMsg: 'Não foi possível salvar o arquivo.\n\nVocê não tem permissão para gravar nesse local, ou o arquivo é somente leitura.',
    saveElsewhereMsg: 'Não foi possível salvar o arquivo.\n\nO arquivo está aberto em outra janela. Nada foi salvo.',
    saveMissingImageMsg: 'Não foi possível salvar o arquivo.\n\nFalta uma imagem do documento na pasta temporária do aplicativo. Nada foi salvo.',
    saveLockedMsg: 'Não foi possível salvar o arquivo.\n\nEle pode estar aberto em outro programa.',
    saveNoSpaceMsg: 'Não foi possível salvar o arquivo.\n\nNão há espaço livre suficiente no disco.',
    saveConverterMsg: 'Não foi possível salvar o arquivo.\n\nO conversor parou antes de terminar. Tente novamente.',
    pdfFontsErrorMsg: 'Não foi possível criar o PDF porque o aplicativo não conseguiu preparar suas fontes. Tente novamente em instantes. Se o problema continuar, reinicie o Euro-Office Lite.',
    printError: 'Erro ao imprimir', printErrorMsg: 'Não foi possível imprimir o documento. Tente novamente.',
    printCopiesError: 'Para impressão direta, insira um número inteiro de cópias entre 1 e 999.',
    printSelectionError: 'Não é possível imprimir exatamente esta seleção. Nada foi enviado à impressora.',
    printBusy: 'A imprimir', printBusyMsg: 'Este documento já está a ser impresso. Conclua ou cancele essa impressão antes de iniciar outra.',
    reviewViewSave: 'Visualização Final ou Original', reviewViewSaveMsg: 'Para usar “Salvar Como” ou “Exportar”, saia da visualização Final ou Original. Selecione Colaboração > Modo de exibição > Marcação e balões e tente novamente.',
    reviewViewNotLeftMsg: 'Não foi possível salvar o documento porque o editor não conseguiu sair da visualização Final ou Original. O arquivo não foi alterado.',
    documents: 'Documentos', all: 'Todos', plainText: 'Texto simples', user: 'Usuário', language: 'Idioma',
    recoveredDocuments: 'Documentos recuperados', recover: 'Recuperar', discard: 'Descartar', discardAll: 'Descartar tudo',
    recentFiles: 'Arquivos recentes', rememberRecent: 'Lembrar arquivos recentes', clearRecent: 'Limpar',
    settings: 'Configurações', interfaceLanguage: 'Idioma da interface', spellCheck: 'Verificação ortográfica', addLanguage: 'Adicionar idioma de verificação ortográfica…',
    appearance: 'Aparência', themeDark: 'Escuro', themeLight: 'Claro',
    documentsFolder: 'Pasta de documentos', templatesFolder: 'Pasta de modelos',
    newFormatSetting: 'Formato padrão dos novos documentos', newFormatOoxml: 'Microsoft Office (OOXML)', newFormatOdf: 'OpenDocument (ODF)',
    newFormatNote: 'Os novos documentos, inclusive os criados a partir de um modelo, são sugeridos neste formato ao serem salvos pela primeira vez.',
    chooseFolder: 'Escolher…', resetFolder: 'Redefinir', folderNotSet: 'Não definida',
    noRecentFiles: 'Ainda não há arquivos recentes', openFailed: 'Não foi possível abrir o arquivo',
    openFailedMsg: 'Não foi possível abrir o arquivo. Ele pode ter sido movido, renomeado ou excluído.',
    openErrorMsg: 'Não foi possível abrir o arquivo. Não é um documento válido ou está danificado.',
    createFailedMsg: 'Não foi possível criar o documento. Tente novamente.',
    openEmptyMsg: 'Não foi possível abrir o arquivo. Ele está vazio.',
    openTextMsg: 'Não foi possível abrir o arquivo. Seu texto não pode ser lido com segurança: não é válido na codificação dele ou tem caracteres NUL, como dados binários e alguns arquivos UTF-16. Salvá-lo como UTF-8 em um editor de texto o torna legível.',
    openTextOutsideBmpMsg: 'Não foi possível abrir o arquivo. Ele tem caracteres, como emojis, que esta versão não consegue ler de um arquivo de texto neste sistema sem perdê-los.',
    openConverterMsg: 'Não foi possível abrir o arquivo. O conversor parou antes de terminar. O arquivo pode estar bom: tente novamente.',
    openOdsLimitMsg: 'Esta planilha contém células demais para este computador. Tente abri-la em um computador com mais memória.',
    insertFailedMsg: 'Não foi possível comparar ou mesclar o arquivo com este documento: não foi possível convertê-lo.',
    openingFile: 'Abrindo {name}…', preparingFonts: 'Preparando fontes…', creatingDocument: 'Criando documento…',
    removeNoteSeparator: 'Linhas de notas',
    noteSeparator: 'Linhas de notas',
    noteSeparatorConfirm: 'Remover as linhas separadoras de notas deste documento? As linhas acima das notas de rodapé e das notas de fim são removidas do arquivo salvo.',
    noteSeparatorConfirmRestore: 'As linhas separadoras de notas foram removidas deste documento. Restaurá-las?',
    noteSeparatorSaveFirst: 'Salve o documento antes de alterar as linhas separadoras de notas. A alteração é feita no arquivo em disco.',
    noteSeparatorNoFile: 'Salve o documento no formato .docx antes de alterar as linhas separadoras de notas.',
    noteSeparatorNotDocx: 'As linhas separadoras de notas só podem ser alteradas em documentos no formato .docx.',
    noteSeparatorNoNotes: 'O documento ainda não tem notas de rodapé nem notas de fim. Insira uma nota primeiro: até lá o separador não é mantido no arquivo.',
    noteSeparatorAlready: 'O separador de notas já foi removido deste documento.',
    noteSeparatorAlreadyPresent: 'Este documento já tem as linhas separadoras de notas.',
    noteSeparatorFailed: 'Não foi possível alterar as linhas separadoras de notas.',
    addLanguageTitle: 'Adicionar idioma',
    languageAdded: 'Instalado como {lang}. Abra um documento para verificar a ortografia.',
    languageAddedRestart: 'Instalado como {lang}. Reinicie o Euro-Office Lite para verificar a ortografia: o verificador carregou seus idiomas quando o primeiro documento foi aberto.',
    languageExists: 'Já há um dicionário {lang} instalado. Substituí-lo pelos arquivos escolhidos?',
    languageReplace: 'Substituir', languageKeep: 'Cancelar',
    languageBusy: 'Outra janela do Euro-Office Lite está instalando o dicionário {detail}. Aguarde até que termine e tente novamente.',
    languageNotAPair: 'Escolha dois arquivos: um terminado em .aff e outro terminado em .dic.',
    languageNamesDiffer: 'Os dois arquivos são de idiomas diferentes ({detail}). Escolha um .aff e um .dic com o mesmo nome, por exemplo es_ES.aff e es_ES.dic.',
    languageBadName: 'O nome de arquivo "{detail}" não é um código de idioma. Renomeie os arquivos para um código como fr_FR e tente novamente.',
    languageUnknown: 'O verificador ortográfico não conhece o código de idioma {detail}. Renomeie os dois arquivos para um código que ele conheça, como fr_FR, e tente novamente.',
    languageNotADictionary: '{detail} não é um arquivo de dicionário hunspell. Está vazio, é uma página da web ou não é um arquivo de texto.',
    languageFailed: 'Não foi possível instalar o dicionário: {detail}',
    locateLinkedFile: 'Localizar o arquivo vinculado'
  },
  ru: {
    editorShortcuts: 'Сочетания клавиш редактора по умолчанию', shortcutNew: 'Создать (кроме PDF)',
    shortcutSave: 'Сохранить', shortcutSaveAs: 'Сохранить как', shortcutPrint: 'Быстрая печать',
    shortcutCut: 'Вырезать', shortcutCopy: 'Копировать', shortcutPaste: 'Вставить',
    document: 'Документ', spreadsheet: 'Таблица', presentation: 'Презентация', markdown: 'Markdown',
    export: 'Экспорт',
    openFile: 'Открыть файл', editPdf: 'Редактировать PDF', newDocument: 'Новый документ', newSpreadsheet: 'Новая таблица',
    newPresentation: 'Новая презентация', unsavedChanges: 'Несохранённые изменения',
    newFromTemplate: 'Создать из шаблона…', templates: 'Шаблоны',
    dmabufSetting: 'Аппаратное ускорение', dmabufAuto: 'Автоматически', dmabufOn: 'Вкл.', dmabufOff: 'Выкл.',
    dmabufRestart: 'Применяется после перезапуска приложения.',
    dmabufEnvSet: 'Приложение запущено с заданной переменной WEBKIT_DISABLE_DMABUF_RENDERER. Используется её значение, эта настройка не действует.',
    titleBarSetting: 'Строка заголовка', titleBarApp: 'От приложения', titleBarSystem: 'От системы', titleBarNone: 'Нет',
    titleBarRestart: 'Применяется после перезапуска приложения.',
    titleBarGnome: 'В GNOME с этим вариантом окно может не перемещаться при перетаскивании.',
    titleBarOverride: 'Приложение запущено с --system-title-bar, --no-title-bar или EURO_OFFICE_LITE_TITLE_BAR. Используется этот выбор, эта настройка не действует.',
    openNewWindowFailedMsg: 'Не удалось открыть файл в новом окне. Текущий документ не изменён.',
    openElsewhereMsg: 'Этот файл уже открыт в другом окне. Работайте с ним в том окне.',
    saveBeforeClose: 'Сохранить изменения перед закрытием?', dontSave: 'Не сохранять',
    saveError: 'Ошибка сохранения', saveErrorMsg: 'Не удалось сохранить файл.\n\nФормат назначения несовместим с этим типом документа.',
    saveDeniedMsg: 'Не удалось сохранить файл.\n\nНет прав на запись в это место, или файл доступен только для чтения.',
    saveElsewhereMsg: 'Не удалось сохранить файл.\n\nФайл открыт в другом окне. Ничего не сохранено.',
    saveMissingImageMsg: 'Не удалось сохранить файл.\n\nВо временной папке приложения отсутствует изображение документа. Ничего не сохранено.',
    saveLockedMsg: 'Не удалось сохранить файл.\n\nВозможно, он открыт в другой программе.',
    saveNoSpaceMsg: 'Не удалось сохранить файл.\n\nНа диске недостаточно свободного места.',
    saveConverterMsg: 'Не удалось сохранить файл.\n\nКонвертер остановился, не завершив работу. Повторите попытку.',
    pdfFontsErrorMsg: 'Не удалось создать PDF, так как приложению не удалось подготовить шрифты. Повторите попытку через несколько секунд. Если ошибка повторится, перезапустите Euro-Office Lite.',
    printError: 'Ошибка печати', printErrorMsg: 'Не удалось напечатать документ. Повторите попытку.',
    printCopiesError: 'Для прямой печати укажите целое число копий от 1 до 999.',
    printSelectionError: 'Невозможно напечатать выбранный фрагмент в точности. На принтер ничего не отправлено.',
    printBusy: 'Печать', printBusyMsg: 'Этот документ уже печатается. Завершите или отмените эту печать, прежде чем начинать новую.',
    reviewViewSave: 'Режим «Измененный документ» или «Исходный документ»', reviewViewSaveMsg: 'Чтобы использовать «Сохранить как» или «Экспорт», выйдите из режима «Измененный документ» или «Исходный документ». Выберите Совместная работа > Отображение > Исправления и выноски и повторите попытку.',
    reviewViewNotLeftMsg: 'Не удалось сохранить документ, так как редактору не удалось выйти из режима «Измененный документ» или «Исходный документ». Файл не изменен.',
    documents: 'Документы', all: 'Все', plainText: 'Обычный текст', user: 'Пользователь', language: 'Язык',
    recoveredDocuments: 'Восстановленные документы', recover: 'Восстановить', discard: 'Отклонить', discardAll: 'Отклонить всё',
    recentFiles: 'Недавние файлы', rememberRecent: 'Запоминать недавние файлы', clearRecent: 'Очистить',
    settings: 'Настройки', interfaceLanguage: 'Язык интерфейса', spellCheck: 'Проверка орфографии', addLanguage: 'Добавить язык проверки орфографии…',
    appearance: 'Оформление', themeDark: 'Тёмная', themeLight: 'Светлая',
    documentsFolder: 'Папка документов', templatesFolder: 'Папка шаблонов',
    newFormatSetting: 'Формат новых документов по умолчанию', newFormatOoxml: 'Microsoft Office (OOXML)', newFormatOdf: 'OpenDocument (ODF)',
    newFormatNote: 'Новые документы, в том числе созданные из шаблона, при первом сохранении предлагается сохранить в этом формате.',
    chooseFolder: 'Выбрать…', resetFolder: 'Сбросить', folderNotSet: 'Не задана',
    noRecentFiles: 'Недавних файлов пока нет', openFailed: 'Не удалось открыть файл',
    openFailedMsg: 'Не удалось открыть файл. Возможно, он был перемещён, переименован или удалён.',
    openErrorMsg: 'Не удалось открыть файл. Это не действительный документ или он повреждён.',
    createFailedMsg: 'Не удалось создать документ. Повторите попытку.',
    openEmptyMsg: 'Не удалось открыть файл. Он пуст.',
    openTextMsg: 'Не удалось открыть файл. Его текст невозможно безопасно прочитать: он недопустим в своей кодировке или содержит символы NUL, как двоичные данные и некоторые файлы UTF-16. Если сохранить его в текстовом редакторе в кодировке UTF-8, его можно будет прочитать.',
    openTextOutsideBmpMsg: 'Не удалось открыть файл. В нём есть символы, например эмодзи, которые эта версия не может прочитать из текстового файла в этой системе без потерь.',
    openConverterMsg: 'Не удалось открыть файл. Конвертер остановился, не завершив работу. Возможно, с файлом всё в порядке: повторите попытку.',
    openOdsLimitMsg: 'В этой таблице слишком много ячеек для этого компьютера. Попробуйте открыть её на компьютере с бо́льшим объёмом оперативной памяти.',
    insertFailedMsg: 'Не удалось сравнить файл с этим документом или объединить с ним: его не удалось преобразовать.',
    openingFile: 'Открытие {name}…', preparingFonts: 'Подготовка шрифтов…', creatingDocument: 'Создание документа…',
    removeNoteSeparator: 'Линии сносок',
    noteSeparator: 'Линии сносок',
    noteSeparatorConfirm: 'Убрать из этого документа линии, отделяющие сноски? Линии над обычными и концевыми сносками будут удалены из сохранённого файла.',
    noteSeparatorConfirmRestore: 'Линии, отделяющие сноски, были убраны из этого документа. Восстановить их?',
    noteSeparatorSaveFirst: 'Сохраните документ, прежде чем изменять линии сносок. Изменение вносится в файл на диске.',
    noteSeparatorNoFile: 'Сохраните документ в формате .docx, прежде чем изменять линии сносок.',
    noteSeparatorNotDocx: 'Линии сносок можно изменить только в документах формата .docx.',
    noteSeparatorNoNotes: 'В документе пока нет ни обычных, ни концевых сносок. Сначала вставьте сноску: до этого разделитель не сохраняется в файле.',
    noteSeparatorAlready: 'Разделитель сносок уже убран из этого документа.',
    noteSeparatorAlreadyPresent: 'В этом документе линии, отделяющие сноски, уже есть.',
    noteSeparatorFailed: 'Не удалось изменить линии сносок.',
    addLanguageTitle: 'Добавить язык',
    languageAdded: 'Установлено как {lang}. Откройте документ, чтобы проверить его орфографию.',
    languageAddedRestart: 'Установлено как {lang}. Перезапустите Euro-Office Lite, чтобы проверить орфографию: средство проверки загрузило свои языки при открытии первого документа.',
    languageExists: 'Словарь {lang} уже установлен. Заменить его выбранными файлами?',
    languageReplace: 'Заменить', languageKeep: 'Отмена',
    languageBusy: 'Другое окно Euro-Office Lite устанавливает словарь {detail}. Дождитесь завершения и повторите попытку.',
    languageNotAPair: 'Выберите два файла: один с расширением .aff и один с расширением .dic.',
    languageNamesDiffer: 'Эти два файла относятся к разным языкам ({detail}). Выберите файлы .aff и .dic с одинаковым именем, например es_ES.aff и es_ES.dic.',
    languageBadName: 'Имя файла «{detail}» не является кодом языка. Переименуйте файлы, указав код, например fr_FR, и повторите попытку.',
    languageUnknown: 'Средство проверки орфографии не знает код языка {detail}. Переименуйте оба файла, указав известный ему код, например fr_FR, и повторите попытку.',
    languageNotADictionary: '{detail} не является файлом словаря hunspell. Он пуст, это веб-страница или не текстовый файл.',
    languageFailed: 'Не удалось установить словарь: {detail}',
    locateLinkedFile: 'Указать связанный файл'
  },
  uk: {
    editorShortcuts: 'Стандартні сполучення клавіш редактора', shortcutNew: 'Створити (крім PDF)',
    shortcutSave: 'Зберегти', shortcutSaveAs: 'Зберегти як', shortcutPrint: 'Швидкий друк',
    shortcutCut: 'Вирізати', shortcutCopy: 'Копіювати', shortcutPaste: 'Вставити',
    document: 'Документ', spreadsheet: 'Таблиця', presentation: 'Презентація', markdown: 'Markdown',
    export: 'Експорт',
    openFile: 'Відкрити файл', editPdf: 'Редагувати PDF', newDocument: 'Новий документ', newSpreadsheet: 'Нова таблиця',
    newPresentation: 'Нова презентація', unsavedChanges: 'Незбережені зміни',
    newFromTemplate: 'Створити з шаблону…', templates: 'Шаблони',
    dmabufSetting: 'Апаратне прискорення', dmabufAuto: 'Автоматично', dmabufOn: 'Увімк.', dmabufOff: 'Вимк.',
    dmabufRestart: 'Застосовується після перезапуску застосунку.',
    dmabufEnvSet: 'Застосунок запущено із заданою змінною WEBKIT_DISABLE_DMABUF_RENDERER. Використовується її значення, цей параметр не діє.',
    titleBarSetting: 'Рядок заголовка', titleBarApp: 'Від застосунку', titleBarSystem: 'Від системи', titleBarNone: 'Немає',
    titleBarRestart: 'Застосовується після перезапуску застосунку.',
    titleBarGnome: 'У GNOME з цим варіантом вікно може не переміщуватися під час перетягування.',
    titleBarOverride: 'Застосунок запущено з --system-title-bar, --no-title-bar або EURO_OFFICE_LITE_TITLE_BAR. Використовується цей вибір, цей параметр не діє.',
    openNewWindowFailedMsg: 'Не вдалося відкрити файл у новому вікні. Поточний документ не змінено.',
    openElsewhereMsg: 'Цей файл уже відкрито в іншому вікні. Працюйте з ним у тому вікні.',
    saveBeforeClose: 'Зберегти зміни перед закриттям?', dontSave: 'Не зберігати',
    saveError: 'Помилка збереження', saveErrorMsg: 'Не вдалося зберегти файл.\n\nФормат призначення несумісний із цим типом документа.',
    saveDeniedMsg: 'Не вдалося зберегти файл.\n\nНемає дозволу на запис у це місце, або файл доступний лише для читання.',
    saveElsewhereMsg: 'Не вдалося зберегти файл.\n\nФайл відкрито в іншому вікні. Нічого не збережено.',
    saveMissingImageMsg: 'Не вдалося зберегти файл.\n\nУ тимчасовій папці застосунку бракує зображення документа. Нічого не збережено.',
    saveLockedMsg: 'Не вдалося зберегти файл.\n\nМожливо, він відкритий в іншій програмі.',
    saveNoSpaceMsg: 'Не вдалося зберегти файл.\n\nНа диску недостатньо вільного місця.',
    saveConverterMsg: 'Не вдалося зберегти файл.\n\nКонвертер зупинився, не завершивши роботу. Спробуйте ще раз.',
    pdfFontsErrorMsg: 'Не вдалося створити PDF, оскільки застосунку не вдалося підготувати шрифти. Спробуйте ще раз за мить. Якщо помилка повториться, перезапустіть Euro-Office Lite.',
    printError: 'Помилка друку', printErrorMsg: 'Не вдалося надрукувати документ. Спробуйте ще раз.',
    printCopiesError: 'Для прямого друку вкажіть цілу кількість копій від 1 до 999.',
    printSelectionError: 'Неможливо надрукувати вибраний фрагмент точно. На принтер нічого не надіслано.',
    printBusy: 'Друк', printBusyMsg: 'Цей документ уже друкується. Завершіть або скасуйте цей друк, перш ніж починати новий.',
    reviewViewSave: 'Режим «Остаточний» або «Початковий»', reviewViewSaveMsg: 'Щоб скористатися «Зберегти як» або «Експорт», вийдіть із режиму «Остаточний» або «Початковий». Виберіть Співпраця > Режим показу > Виправлення та виноски та спробуйте ще раз.',
    reviewViewNotLeftMsg: 'Не вдалося зберегти документ, оскільки редактору не вдалося вийти з режиму «Остаточний» або «Початковий». Файл не змінено.',
    documents: 'Документи', all: 'Усі', plainText: 'Звичайний текст', user: 'Користувач', language: 'Мова',
    recoveredDocuments: 'Відновлені документи', recover: 'Відновити', discard: 'Відхилити', discardAll: 'Відхилити все',
    recentFiles: 'Нещодавні файли', rememberRecent: 'Запам\'ятовувати нещодавні файли', clearRecent: 'Очистити',
    settings: 'Налаштування', interfaceLanguage: 'Мова інтерфейсу', spellCheck: 'Перевірка правопису', addLanguage: 'Додати мову перевірки правопису…',
    appearance: 'Оформлення', themeDark: 'Темна', themeLight: 'Світла',
    documentsFolder: 'Папка документів', templatesFolder: 'Папка шаблонів',
    newFormatSetting: 'Типовий формат нових документів', newFormatOoxml: 'Microsoft Office (OOXML)', newFormatOdf: 'OpenDocument (ODF)',
    newFormatNote: 'Нові документи, зокрема створені з шаблону, під час першого збереження пропонується зберегти в цьому форматі.',
    chooseFolder: 'Вибрати…', resetFolder: 'Скинути', folderNotSet: 'Не задано',
    noRecentFiles: 'Нещодавніх файлів поки немає', openFailed: 'Не вдалося відкрити файл',
    openFailedMsg: 'Не вдалося відкрити файл. Можливо, його переміщено, перейменовано або видалено.',
    openErrorMsg: 'Не вдалося відкрити файл. Це не дійсний документ або його пошкоджено.',
    createFailedMsg: 'Не вдалося створити документ. Спробуйте ще раз.',
    openEmptyMsg: 'Не вдалося відкрити файл. Він порожній.',
    openTextMsg: 'Не вдалося відкрити файл. Його текст неможливо безпечно прочитати: він недійсний у своєму кодуванні або містить символи NUL, як двійкові дані та деякі файли UTF-16. Якщо зберегти його в текстовому редакторі в кодуванні UTF-8, його можна буде прочитати.',
    openTextOutsideBmpMsg: 'Не вдалося відкрити файл. У ньому є символи, наприклад емодзі, які ця версія не може прочитати з текстового файлу в цій системі без втрат.',
    openConverterMsg: 'Не вдалося відкрити файл. Конвертер зупинився, не завершивши роботу. Можливо, з файлом усе гаразд: спробуйте ще раз.',
    openOdsLimitMsg: 'У цій таблиці забагато клітинок для цього комп’ютера. Спробуйте відкрити її на комп’ютері з більшим обсягом оперативної пам’яті.',
    insertFailedMsg: 'Не вдалося порівняти файл із цим документом або об\'єднати з ним: його не вдалося перетворити.',
    openingFile: 'Відкриття {name}…', preparingFonts: 'Підготовка шрифтів…', creatingDocument: 'Створення документа…',
    removeNoteSeparator: 'Лінії виносок',
    noteSeparator: 'Лінії виносок',
    noteSeparatorConfirm: 'Прибрати з цього документа лінії, що відокремлюють виноски? Лінії над звичайними та кінцевими виносками буде вилучено зі збереженого файлу.',
    noteSeparatorConfirmRestore: 'Лінії, що відокремлюють виноски, було прибрано з цього документа. Відновити їх?',
    noteSeparatorSaveFirst: 'Збережіть документ, перш ніж змінювати лінії виносок. Зміну буде внесено до файлу на диску.',
    noteSeparatorNoFile: 'Збережіть документ у форматі .docx, перш ніж змінювати лінії виносок.',
    noteSeparatorNotDocx: 'Лінії виносок можна змінити лише в документах формату .docx.',
    noteSeparatorNoNotes: 'У документі поки немає ні звичайних, ні кінцевих виносок. Спочатку вставте виноску: до цього роздільник не зберігається у файлі.',
    noteSeparatorAlready: 'Роздільник виносок уже прибрано з цього документа.',
    noteSeparatorAlreadyPresent: 'У цьому документі лінії, що відокремлюють виноски, уже є.',
    noteSeparatorFailed: 'Не вдалося змінити лінії виносок.',
    addLanguageTitle: 'Додати мову',
    languageAdded: 'Встановлено як {lang}. Відкрийте документ, щоб перевірити його правопис.',
    languageAddedRestart: 'Встановлено як {lang}. Перезапустіть Euro-Office Lite, щоб перевірити правопис: засіб перевірки завантажив свої мови під час відкриття першого документа.',
    languageExists: 'Словник {lang} уже встановлено. Замінити його вибраними файлами?',
    languageReplace: 'Замінити', languageKeep: 'Скасувати',
    languageBusy: 'Інше вікно Euro-Office Lite встановлює словник {detail}. Дочекайтеся завершення й спробуйте ще раз.',
    languageNotAPair: 'Виберіть два файли: один із розширенням .aff і один із розширенням .dic.',
    languageNamesDiffer: 'Ці два файли стосуються різних мов ({detail}). Виберіть файли .aff і .dic з однаковою назвою, наприклад es_ES.aff і es_ES.dic.',
    languageBadName: 'Назва файлу «{detail}» не є кодом мови. Перейменуйте файли, указавши код, наприклад fr_FR, і спробуйте ще раз.',
    languageUnknown: 'Засіб перевірки правопису не знає коду мови {detail}. Перейменуйте обидва файли, указавши відомий йому код, наприклад fr_FR, і спробуйте ще раз.',
    languageNotADictionary: '{detail} не є файлом словника hunspell. Він порожній, це вебсторінка або не текстовий файл.',
    languageFailed: 'Не вдалося встановити словник: {detail}',
    locateLinkedFile: 'Указати пов\'язаний файл'
  },
  zh: {
    editorShortcuts: '编辑器默认快捷键', shortcutNew: '新建（PDF 除外）',
    shortcutSave: '保存', shortcutSaveAs: '另存为', shortcutPrint: '快速打印',
    shortcutCut: '剪切', shortcutCopy: '复制', shortcutPaste: '粘贴',
    document: '文档', spreadsheet: '电子表格', presentation: '演示文稿', markdown: 'Markdown',
    export: '导出',
    openFile: '打开文件', editPdf: '编辑 PDF', newDocument: '新建文档', newSpreadsheet: '新建电子表格',
    newPresentation: '新建演示文稿', unsavedChanges: '未保存的更改',
    newFromTemplate: '从模板新建…', templates: '模板',
    dmabufSetting: '硬件加速', dmabufAuto: '自动', dmabufOn: '开启', dmabufOff: '关闭',
    dmabufRestart: '重启应用后生效。',
    dmabufEnvSet: '启动应用时已设置 WEBKIT_DISABLE_DMABUF_RENDERER，将使用该值，此设置不生效。',
    titleBarSetting: '标题栏', titleBarApp: '应用自带', titleBarSystem: '系统提供', titleBarNone: '无',
    titleBarRestart: '重启应用后生效。',
    titleBarGnome: '在 GNOME 中，使用此选项时可能无法拖动窗口。',
    titleBarOverride: '启动应用时使用了 --system-title-bar、--no-title-bar 或 EURO_OFFICE_LITE_TITLE_BAR，将使用该选择，此设置不生效。',
    openNewWindowFailedMsg: '无法在新窗口中打开文件。当前文档未更改。',
    openElsewhereMsg: '此文件已在另一个窗口中打开。请在该窗口中编辑它。',
    saveBeforeClose: '关闭前是否保存更改？', dontSave: '不保存',
    saveError: '保存错误', saveErrorMsg: '无法保存文件。\n\n目标格式与此文档类型不兼容。',
    saveDeniedMsg: '无法保存文件。\n\n您没有写入该位置的权限，或该文件为只读。',
    saveElsewhereMsg: '无法保存文件。\n\n该文件已在另一个窗口中打开。未保存任何内容。',
    saveMissingImageMsg: '无法保存文件。\n\n应用程序的临时文件夹中缺少文档的一张图片。未保存任何内容。',
    saveLockedMsg: '无法保存文件。\n\n该文件可能已在其他程序中打开。',
    saveNoSpaceMsg: '无法保存文件。\n\n磁盘可用空间不足。',
    saveConverterMsg: '无法保存文件。\n\n转换器在完成之前已停止。请重试。',
    pdfFontsErrorMsg: '无法创建 PDF，因为应用无法准备字体。请稍后重试。如果问题仍然存在，请重新启动 Euro-Office Lite。',
    printError: '打印错误', printErrorMsg: '无法打印文档。请重试。',
    printCopiesError: '直接打印时，请输入 1 到 999 之间的整数作为打印份数。',
    printSelectionError: '无法完全按照所选范围打印。未向打印机发送任何内容。',
    printBusy: '正在打印', printBusyMsg: '此文档正在打印。请先完成或取消该打印，然后再开始新的打印。',
    reviewViewSave: '“最终状态”或“原始状态”视图', reviewViewSaveMsg: '要使用“另存为”或“导出”，请退出“最终状态”或“原始状态”视图。选择 协作 > 显示模式 > 标记和内容气球，然后重试。',
    reviewViewNotLeftMsg: '无法保存文档，因为编辑器无法退出“最终状态”或“原始状态”视图。文件未被更改。',
    documents: '文档', all: '所有文件', plainText: '纯文本', user: '用户', language: '语言',
    recoveredDocuments: '已恢复的文档', recover: '恢复', discard: '丢弃', discardAll: '全部丢弃',
    recentFiles: '最近的文件', rememberRecent: '记住最近的文件', clearRecent: '清除',
    settings: '设置', interfaceLanguage: '界面语言', spellCheck: '拼写检查', addLanguage: '添加拼写检查语言…',
    appearance: '外观', themeDark: '深色', themeLight: '浅色',
    documentsFolder: '文档文件夹', templatesFolder: '模板文件夹',
    newFormatSetting: '新文档的默认格式', newFormatOoxml: 'Microsoft Office (OOXML)', newFormatOdf: 'OpenDocument (ODF)',
    newFormatNote: '新文档（包括从模板创建的文档）首次保存时建议使用此格式。',
    chooseFolder: '选择…', resetFolder: '重置', folderNotSet: '未设置',
    noRecentFiles: '暂无最近的文件', openFailed: '无法打开文件',
    openFailedMsg: '无法打开文件。它可能已被移动、重命名或删除。',
    openErrorMsg: '无法打开文件。它不是有效的文档，或者已损坏。',
    createFailedMsg: '无法创建文档。请重试。',
    openEmptyMsg: '无法打开文件。文件为空。',
    openTextMsg: '无法打开文件。无法安全读取其文本：其内容在所用编码中无效，或包含 NUL 字符（二进制数据和某些 UTF-16 文件就是如此）。在文本编辑器中将其另存为 UTF-8 即可读取。',
    openTextOutsideBmpMsg: '无法打开文件。文件包含表情符号等字符，此版本在此系统上无法在不丢失这些字符的情况下从文本文件中读取它们。',
    openConverterMsg: '无法打开文件。转换器在完成之前已停止。文件可能没有问题：请重试。',
    openOdsLimitMsg: '此电子表格的单元格数量超出了本机的处理能力。请尝试在内存更大的计算机上打开。',
    insertFailedMsg: '无法将该文件与此文档进行比较或合并：无法转换该文件。',
    openingFile: '正在打开 {name}…', preparingFonts: '正在准备字体…', creatingDocument: '正在创建文档…',
    removeNoteSeparator: '脚注/尾注线',
    noteSeparator: '脚注/尾注线',
    noteSeparatorConfirm: '要移除此文档中的脚注/尾注分隔线吗？脚注和尾注上方的横线将从保存的文件中移除。',
    noteSeparatorConfirmRestore: '此文档的脚注/尾注分隔线已被移除。要恢复它们吗？',
    noteSeparatorSaveFirst: '请先保存文档，然后再更改脚注/尾注分隔线。更改是在磁盘上的文件中进行的。',
    noteSeparatorNoFile: '请先将文档保存为 .docx 格式，然后再更改脚注/尾注分隔线。',
    noteSeparatorNotDocx: '只能在 .docx 格式的文档中更改脚注/尾注分隔线。',
    noteSeparatorNoNotes: '该文档尚无脚注或尾注。请先插入一条脚注或尾注：在此之前，分隔线不会保存到文件中。',
    noteSeparatorAlready: '该文档的脚注/尾注分隔线已经移除。',
    noteSeparatorAlreadyPresent: '此文档已有脚注/尾注分隔线。',
    noteSeparatorFailed: '无法更改脚注/尾注分隔线。',
    addLanguageTitle: '添加语言',
    languageAdded: '已安装为 {lang}。请打开文档以检查其拼写。',
    languageAddedRestart: '已安装为 {lang}。请重新启动 Euro-Office Lite 以检查其拼写：拼写检查器在打开第一个文档时已加载其语言。',
    languageExists: '已安装 {lang} 词典。是否用所选文件替换它？',
    languageReplace: '替换', languageKeep: '取消',
    languageBusy: '另一个 Euro-Office Lite 窗口正在安装 {detail} 词典。请等待其完成后重试。',
    languageNotAPair: '请选择两个文件：一个以 .aff 结尾，一个以 .dic 结尾。',
    languageNamesDiffer: '这两个文件对应不同的语言（{detail}）。请选择名称相同的 .aff 和 .dic 文件，例如 es_ES.aff 和 es_ES.dic。',
    languageBadName: '文件名“{detail}”不是语言代码。请将文件重命名为 fr_FR 这样的代码，然后重试。',
    languageUnknown: '拼写检查器不识别语言代码 {detail}。请将两个文件重命名为它能识别的代码（如 fr_FR），然后重试。',
    languageNotADictionary: '{detail} 不是 hunspell 词典文件。它为空、是网页或不是文本文件。',
    languageFailed: '无法安装词典：{detail}',
    locateLinkedFile: '定位链接的文件'
  },
  ja: {
    editorShortcuts: 'エディターの既定のショートカット', shortcutNew: '新規作成（PDF を除く）',
    shortcutSave: '保存', shortcutSaveAs: '名前を付けて保存', shortcutPrint: 'クイック印刷',
    shortcutCut: '切り取り', shortcutCopy: 'コピー', shortcutPaste: '貼り付け',
    document: 'ドキュメント', spreadsheet: 'スプレッドシート', presentation: 'プレゼンテーション', markdown: 'Markdown',
    export: 'エクスポート',
    openFile: 'ファイルを開く', editPdf: 'PDF を編集', newDocument: '新規ドキュメント', newSpreadsheet: '新規スプレッドシート',
    newPresentation: '新規プレゼンテーション', unsavedChanges: '未保存の変更',
    newFromTemplate: 'テンプレートから新規作成…', templates: 'テンプレート',
    dmabufSetting: 'ハードウェアアクセラレーション', dmabufAuto: '自動', dmabufOn: 'オン', dmabufOff: 'オフ',
    dmabufRestart: 'アプリを再起動すると反映されます。',
    dmabufEnvSet: 'アプリは WEBKIT_DISABLE_DMABUF_RENDERER を設定した状態で起動されました。その値が使われ、この設定は無効です。',
    titleBarSetting: 'タイトルバー', titleBarApp: 'アプリ', titleBarSystem: 'システム', titleBarNone: 'なし',
    titleBarRestart: 'アプリを再起動すると反映されます。',
    titleBarGnome: 'GNOME では、このオプションを選ぶとウィンドウをドラッグで移動できない場合があります。',
    titleBarOverride: 'アプリは --system-title-bar、--no-title-bar または EURO_OFFICE_LITE_TITLE_BAR を指定して起動されました。その指定が使われ、この設定は無効です。',
    openNewWindowFailedMsg: '新しいウィンドウでファイルを開けませんでした。現在のドキュメントは変更されていません。',
    openElsewhereMsg: 'このファイルは別のウィンドウで既に開かれています。そのウィンドウで作業してください。',
    saveBeforeClose: '閉じる前に変更を保存しますか？', dontSave: '保存しない',
    saveError: '保存エラー', saveErrorMsg: 'ファイルを保存できませんでした。\n\n対象の形式はこのドキュメントタイプと互換性がありません。',
    saveDeniedMsg: 'ファイルを保存できませんでした。\n\nその場所への書き込み権限がないか、ファイルが読み取り専用です。',
    saveElsewhereMsg: 'ファイルを保存できませんでした。\n\nこのファイルは別のウィンドウで開かれています。何も保存されていません。',
    saveMissingImageMsg: 'ファイルを保存できませんでした。\n\nアプリの一時フォルダーにドキュメントの画像がありません。何も保存されていません。',
    saveLockedMsg: 'ファイルを保存できませんでした。\n\n別のプログラムで開かれている可能性があります。',
    saveNoSpaceMsg: 'ファイルを保存できませんでした。\n\nディスクの空き容量が足りません。',
    saveConverterMsg: 'ファイルを保存できませんでした。\n\nコンバーターが完了前に停止しました。もう一度お試しください。',
    pdfFontsErrorMsg: 'アプリがフォントを準備できなかったため、PDF を作成できませんでした。しばらくしてからもう一度お試しください。問題が解決しない場合は、Euro-Office Lite を再起動してください。',
    printError: '印刷エラー', printErrorMsg: 'ドキュメントを印刷できませんでした。もう一度お試しください。',
    printCopiesError: '直接印刷する場合は、部数を 1 から 999 までの整数で入力してください。',
    printSelectionError: '選択した範囲を正確に印刷できません。プリンターには何も送信されていません。',
    printBusy: '印刷中', printBusyMsg: 'このドキュメントはすでに印刷中です。その印刷を完了するかキャンセルしてから、次の印刷を開始してください。',
    reviewViewSave: '「最終版」または「初版」表示', reviewViewSaveMsg: '「名前を付けて保存」または「エクスポート」を使用するには、「最終版」または「初版」表示を終了してください。共同編集 > 表示モード > マークアップとバルーン を選択してから、もう一度お試しください。',
    reviewViewNotLeftMsg: 'エディターが「最終版」または「初版」表示を終了できなかったため、ドキュメントを保存できませんでした。ファイルは変更されていません。',
    documents: 'ドキュメント', all: 'すべて', plainText: 'プレーンテキスト', user: 'ユーザー', language: '言語',
    recoveredDocuments: '復元されたドキュメント', recover: '復元', discard: '破棄', discardAll: 'すべて破棄',
    recentFiles: '最近使用したファイル', rememberRecent: '最近使用したファイルを記憶する', clearRecent: 'クリア',
    settings: '設定', interfaceLanguage: '表示言語', spellCheck: 'スペルチェック', addLanguage: 'スペルチェックの言語を追加…',
    appearance: '外観', themeDark: 'ダーク', themeLight: 'ライト',
    documentsFolder: 'ドキュメントのフォルダー', templatesFolder: 'テンプレートのフォルダー',
    newFormatSetting: '新しいドキュメントの既定の形式', newFormatOoxml: 'Microsoft Office (OOXML)', newFormatOdf: 'OpenDocument (ODF)',
    newFormatNote: '新しいドキュメント（テンプレートから作成したものを含む）は、初回の保存時にこの形式で保存するよう提案されます。',
    chooseFolder: '選択…', resetFolder: 'リセット', folderNotSet: '未設定',
    noRecentFiles: '最近使用したファイルはありません', openFailed: 'ファイルを開けませんでした',
    openFailedMsg: 'ファイルを開けませんでした。移動、名前の変更、または削除された可能性があります。',
    openErrorMsg: 'ファイルを開けませんでした。有効なドキュメントではないか、破損しています。',
    createFailedMsg: 'ドキュメントを作成できませんでした。もう一度お試しください。',
    openEmptyMsg: 'ファイルを開けませんでした。ファイルが空です。',
    openTextMsg: 'ファイルを開けませんでした。テキストを安全に読み取れません。エンコードとして無効か、バイナリデータや一部の UTF-16 ファイルのように NUL 文字が含まれています。テキストエディターで UTF-8 として保存すると読み取れるようになります。',
    openTextOutsideBmpMsg: 'ファイルを開けませんでした。絵文字などの文字が含まれており、このバージョンではこのシステム上でテキストファイルから文字を失わずに読み取ることができません。',
    openConverterMsg: 'ファイルを開けませんでした。コンバーターが完了前に停止しました。ファイルに問題がない可能性があります。もう一度お試しください。',
    openOdsLimitMsg: 'このスプレッドシートはセルが多すぎるため、このコンピューターでは開けません。メモリの多いコンピューターで開いてみてください。',
    insertFailedMsg: 'ファイルをこのドキュメントと比較または統合できませんでした。変換できませんでした。',
    openingFile: '{name} を開いています…', preparingFonts: 'フォントを準備しています…', creatingDocument: 'ドキュメントを作成しています…',
    removeNoteSeparator: '注の区切り線',
    noteSeparator: '注の区切り線',
    noteSeparatorConfirm: 'この文書から注の区切り線を削除しますか？脚注と文末脚注の上にある線が、保存されるファイルから削除されます。',
    noteSeparatorConfirmRestore: 'この文書からは注の区切り線が削除されています。元に戻しますか？',
    noteSeparatorSaveFirst: '注の区切り線を変更する前にドキュメントを保存してください。変更はディスク上のファイルに対して行われます。',
    noteSeparatorNoFile: '注の区切り線を変更する前に、ドキュメントを .docx 形式で保存してください。',
    noteSeparatorNotDocx: '注の区切り線を変更できるのは .docx 形式のドキュメントだけです。',
    noteSeparatorNoNotes: 'このドキュメントにはまだ脚注も文末脚注もありません。先に注を挿入してください。それまで区切り線はファイルに保存されません。',
    noteSeparatorAlready: 'このドキュメントの注の区切り線はすでに削除されています。',
    noteSeparatorAlreadyPresent: 'この文書にはすでに注の区切り線があります。',
    noteSeparatorFailed: '注の区切り線を変更できませんでした。',
    addLanguageTitle: '言語を追加',
    languageAdded: '{lang} としてインストールしました。ドキュメントを開くとスペルをチェックできます。',
    languageAddedRestart: '{lang} としてインストールしました。スペルをチェックするには Euro-Office Lite を再起動してください。スペルチェックは最初のドキュメントを開いたときに言語を読み込みました。',
    languageExists: '{lang} の辞書はすでにインストールされています。選択したファイルで置き換えますか？',
    languageReplace: '置き換える', languageKeep: 'キャンセル',
    languageBusy: '別の Euro-Office Lite のウィンドウが {detail} の辞書をインストールしています。完了するまで待ってから、もう一度お試しください。',
    languageNotAPair: '2 つのファイルを選択してください。拡張子が .aff のものと .dic のものを 1 つずつ選びます。',
    languageNamesDiffer: '2 つのファイルの言語が異なります（{detail}）。同じ名前の .aff と .dic を選択してください。例: es_ES.aff と es_ES.dic。',
    languageBadName: 'ファイル名「{detail}」は言語コードではありません。fr_FR のようなコードにファイル名を変更して、もう一度お試しください。',
    languageUnknown: 'スペルチェックは言語コード {detail} を認識できません。両方のファイル名を fr_FR など認識できるコードに変更して、もう一度お試しください。',
    languageNotADictionary: '{detail} は hunspell の辞書ファイルではありません。空であるか、Web ページであるか、テキストファイルではありません。',
    languageFailed: '辞書をインストールできませんでした：{detail}',
    locateLinkedFile: 'リンクされたファイルを探す'
  }
};

function _detectLang() {
  var stored = localStorage.getItem('eo-ui-lang');
  if (stored) return stored;
  var nav = (navigator.language || navigator.userLanguage || 'en').toLowerCase();
  var found = null;
  for (var i = 0; i < _SUPPORTED_LANGS.length; i++) {
    if (_SUPPORTED_LANGS[i].code === nav) { found = _SUPPORTED_LANGS[i]; break; }
  }
  if (!found) {
    var prefix = nav.split('-')[0];
    for (var i = 0; i < _SUPPORTED_LANGS.length; i++) {
      if (_SUPPORTED_LANGS[i].code === prefix) { found = _SUPPORTED_LANGS[i]; break; }
    }
  }
  var detected = found ? found.code : 'en';
  return detected;
}

function _t(key) {
  var lang = window._eoCurrentLang || 'en';
  var strings = _UI_STRINGS[lang] || _UI_STRINGS['en'] || {};
  return strings[key] || (_UI_STRINGS['en'] && _UI_STRINGS['en'][key]) || key;
}

window._eoCurrentLang = _detectLang();
// A generic interface language can keep the user's regional spelling.
// The two Portuguese, Chinese and Serbian choices already specify a variant.
function _eoBlankLanguage(docType) {
  var ui = window._eoCurrentLang;
  var variants = {
    pt: 'pt-BR', 'pt-pt': 'pt-PT', zh: 'zh-CN', 'zh-tw': 'zh-TW',
    sr: 'sr-Latn-RS', 'sr-cyrl': 'sr-Cyrl-RS', no: 'nb-NO', az: 'az-Latn-AZ'
  };
  if (!_SUPPORTED_LANGS.some(function(item) { return item.code === ui; })) return 'en-US';
  if (variants[ui]) return variants[ui];
  // Only regional alternatives understood by both LanguageInfo and x2t.
  // Unrecognized tags (including es-CU, ro-MD and ru-MD) import as English.
  var alternatives = {
    ar: 'DZ BH IQ JO KW LB LY MA OM QA SA SY TN AE YE',
    de: 'AT LI LU CH',
    en: 'AU BZ CA IN IE JM MY NZ PH SG ZA TT GB ZW HK ID',
    es: 'AR BO CL CO CR DO EC SV GT HN MX NI PA PY PE PR US UY VE',
    fr: 'BE CA LU MC CH HT CG CI CM MA ML RE SN',
    it: 'CH', ms: 'BN', nl: 'BE', sv: 'FI', ur: 'IN'
  };
  var system = (navigator.language || '').split('-');
  // Sheets select their dictionary directly, without an x2t language tag.
  if (docType === 'cell' && ui === 'en' && /^en-029(?:-|$)/i.test(navigator.language)) return 'en-029';
  if (system[0].toLowerCase() === ui && alternatives[ui]) {
    var region = system.find(function(part, i) { return i > 0 && /^[a-z]{2}$/i.test(part); });
    if (region && alternatives[ui].split(' ').includes(region.toUpperCase())) {
      return ui + '-' + region.toUpperCase();
    }
  }
  return ui + '-' + new Intl.Locale(ui).maximize().region;
}

window._t = _t;
window._SUPPORTED_LANGS = _SUPPORTED_LANGS;
window._eoSetLang = function(code) {
  window._eoCurrentLang = code;
  localStorage.setItem('eo-ui-lang', code);
};

// ── end i18n ──

function _eoEditorBinData(ref) {
  var binData = ref.editor.asc_nativeGetFile();
  if (!binData) {
    // The caller's catch tells the user and releases the editor.
    throw new Error('Print aborted: asc_nativeGetFile returned no data');
  }
  return typeof binData === 'string' ? btoa(binData) : _eoBytesToBase64(new Uint8Array(binData));
}

// Hands the open document or a quick-print snapshot to the backend as Editor.bin.
async function _eoWriteEditorBin(ref, data = _eoEditorBinData(ref)) {
  await invoke('write_editor_bin', { data: data });
}

function _eoBytesToBase64(bytes) {
  var binary = '';
  for (var i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]);
  return btoa(binary);
}

// The locale chosen in the spreadsheet editor, for its PDF: without one x2t
// formats numbers and dates for en-US. Null for the other editors, and while
// asc_getLocale has no positive integer to give.
function _eoSheetLocale(ref) {
  if (window.AscDesktopEditor._currentDocType !== 'cell') return null;
  if (typeof ref.editor.asc_getLocale !== 'function') return null;
  var lcid = ref.editor.asc_getLocale();
  if (!Number.isInteger(lcid) || lcid <= 0) return null;
  return lcid;
}

// The arguments of a command that writes a PDF of the open document, with the
// spreadsheet's locale when there is one.
function _eoWithSheetLocale(ref, args) {
  var lcid = _eoSheetLocale(ref);
  if (lcid !== null) args.lcid = lcid;
  return args;
}

// c_oAscPrintType.EntireWorkbook in sdkjs: "All sheets" in the print panel
// and in the PDF export of the spreadsheet editor.
var EO_PRINT_ENTIRE_WORKBOOK = 1;

// The arguments of a command that writes a PDF of the open spreadsheet, with
// all its sheets when the editor asked for them. The backend prints the
// active sheet when told nothing.
function _eoWithAllSheets(args, printType, ignorePrintArea) {
  if (window.AscDesktopEditor._currentDocType !== 'cell') return args;
  if (printType !== EO_PRINT_ENTIRE_WORKBOOK) return args;
  args.allSheets = true;
  if (ignorePrintArea === true) args.ignorePrintArea = true;
  return args;
}

// What the print panel picked. sdkjs leaves it in the editor window for the
// native print of the desktop app to read (_printDesktop in cell/api.js). It
// is taken out as it is read: printing without the panel must not
// print what an earlier panel picked. The quick print leaves a choice there
// too, but nobody picked it: it counts as no choice.
function _eoTakePrintPanelChoice(ref) {
  if (!ref.ew) return null;
  var options = ref.ew.AscDesktopEditor_PrintOptions;
  ref.ew.AscDesktopEditor_PrintOptions = undefined;
  var picked = options && options.advancedOptions;
  if (!picked || typeof picked.asc_getPrintType !== 'function') return null;
  if (_eoIsQuickPrint(picked)) return null;
  return picked;
}

// The quick print of the spreadsheet editor marks its options as such.
function _eoIsQuickPrint(picked) {
  if (typeof picked.asc_getNativeOptions !== 'function') return false;
  var nativeOptions = picked.asc_getNativeOptions();
  return !!nativeOptions && nativeOptions.quickPrint === true;
}

// A spreadsheet printed without the panel (such as quick print) prints
// every visible sheet, each within its print area.
function _eoWithSheetsOfPrintPanel(args, picked) {
  if (!picked) return _eoWithAllSheets(args, EO_PRINT_ENTIRE_WORKBOOK, false);
  var ignorePrintArea = typeof picked.asc_getIgnorePrintArea === 'function' && picked.asc_getIgnorePrintArea();
  return _eoWithAllSheets(args, picked.asc_getPrintType(), ignorePrintArea);
}

// The spreadsheet panel reuses its settings. Keep the choice made at the
// click, before waiting for a save, even if the panel reopens meanwhile.
function _eoWindowsSheetChoice(picked, editor) {
  if (!picked) throw new Error('Missing spreadsheet print settings');
  var type = picked.asc_getPrintType();
  var choice = { type: type, ignore: picked.asc_getIgnorePrintArea() };
  // x2t can print the whole workbook or just the active sheet. Neither
  // represents a cell selection or a group of selected tabs.
  if (type === 0) {
    if (choice.ignore) throw new Error('Only the whole workbook can ignore print areas');
    var tabs = picked.asc_getActiveSheetsArray();
    if (!Array.isArray(tabs) || tabs.length !== 1 || !Number.isInteger(tabs[0]) || tabs[0] < 0) {
      throw new Error('Expected a single active sheet');
    }
    choice.active = tabs[0];
    choice.id = editor.asc_getActiveWorksheetId();
    if (choice.active !== editor.asc_getActiveWorksheetIndex() || choice.id == null || choice.id === '') {
      throw new Error('Cannot identify the selected sheet');
    }
  } else if (type !== EO_PRINT_ENTIRE_WORKBOOK) {
    throw new Error('Unsupported spreadsheet print selection');
  }
  var start = picked.asc_getStartPageIndex();
  var end = picked.asc_getEndPageIndex();
  if (start !== null || end !== null) {
    choice.pages = _eoSheetPrintPage(start) + '-' + _eoSheetPrintPage(end);
  }
  return choice;
}

// Spreadsheet indices start at zero. A blank end of the range is null.
function _eoSheetPrintPage(index) {
  if (index === null) return '';
  if (!Number.isSafeInteger(index) || index < 0) throw new Error('Invalid spreadsheet page');
  return String(index + 1);
}

// What the PDF export picked: sdkjs hands it to LocalFileSave as JSON
// (DesktopOfflineAppDocumentStartSave in cell/Local/api.js).
function _eoWithSheetsOfExport(args, jsonOptions) {
  var options = null;
  try {
    options = JSON.parse(jsonOptions);
  } catch(e) {
    return args;
  }
  if (!options || !options.adjustOptions) return args;
  var layout = options.spreadsheetLayout || {};
  return _eoWithAllSheets(args, options.adjustOptions.printType, layout.ignorePrintArea);
}

// The PDF editor's changes to the open PDF, in base64. They describe the file
// as it was opened; the backend applies them to it.
function _eoPdfChanges(ref) {
  var changes = ref.editor.getDocumentRenderer().Save();
  if (!changes) throw new Error('the PDF editor returned no changes');
  return _eoBytesToBase64(changes);
}

// Save As with a PDF open writes a PDF, so the dialog offers nothing else.
var EO_PDF_SAVE_FILTERS = [{ name: 'PDF', extensions: ['pdf'] }];

async function _eoPickPdfTarget() {
  return invoke('pick_save_target', { filters: EO_PDF_SAVE_FILTERS, requestedExt: 'pdf' });
}

// Saves the open PDF, over itself or, for Save As, where the user picks. Ends
// the editor's save the way the other editors do.
async function _eoSavePdf(ref, isSaveAs, wasModified) {
  var target = null;
  if (isSaveAs) {
    target = await _eoPickPdfTarget();
    if (!_eoSameEditor(ref)) return;
    if (!target) {
      _eoEndSaveKeepingModified(ref, wasModified);
      return;
    }
  }
  var token = target ? target.token : null;
  try {
    if (!_eoSameRevision(ref)) {
      _eoEndSaveKeepingModified(ref, wasModified);
      return;
    }
    _eoRequireSaveAck(await invoke('save_pdf', { data: _eoPdfChanges(ref), token: token }));
  } catch (e) {
    window._eoLog('[SAVE] pdf failed: ' + ((e && e.message) || e));
    await _eoFailSave(ref, e, wasModified);
    return;
  }
  if (!_eoSameEditor(ref)) return;
  if (target) {
    _eoDestination++;
    _eoShowSavedName(target.name);
  }
  return _eoWritten(ref, false);
}

// The saved file's name in the window title and the editor's title fields.
function _eoShowSavedName(savedName) {
  invoke('set_window_title', { name: savedName }).catch(function(){});
  try {
    var frames = document.querySelectorAll('iframe');
    for (var fi = 0; fi < frames.length; fi++) {
      try {
        var titleInput = frames[fi].contentDocument.querySelector('#title-doc-name');
        if (titleInput) titleInput.value = savedName;
        var ribInput = frames[fi].contentDocument.querySelector('#rib-doc-name');
        if (ribInput) ribInput.value = savedName;
      } catch(te) {}
    }
  } catch(te) {}
}

// Whether the backend's error starts with `cause`, the name it gives a failure
// it could tell apart.
function _eoErrorStartsWith(error, cause) {
  var text = (error && error.message) || String(error);
  return text.indexOf(cause) === 0;
}

// The message for the cause a failed conversion to the editor's format starts
// with (converter.rs), or null when the backend names none.
function _eoOpenErrorCause(error) {
  if (_eoErrorStartsWith(error, 'text-not-readable')) return 'openTextMsg';
  if (_eoErrorStartsWith(error, 'text-outside-bmp')) return 'openTextOutsideBmpMsg';
  if (_eoErrorStartsWith(error, 'empty-file')) return 'openEmptyMsg';
  if (_eoErrorStartsWith(error, 'x2t-stopped')) return 'openConverterMsg';
  if (_eoErrorStartsWith(error, 'ods-cell-limit')) return 'openOdsLimitMsg';
  return null;
}

function _eoShowOpenFailure(messageKey) {
  return window.__TAURI__.dialog.message(
    _t(messageKey),
    { title: _t('openFailed'), kind: 'error' }
  );
}

// One dialog for every failed open. The Rust side already refuses a file the
// converter cannot read, but the reason only reached js-debug.log: the user saw
// the start screen come back and nothing else (Issue #38). The raw error stays
// in the log, the user gets a translated message: the cause when the backend
// names one, a generic one otherwise.
// `error` is what the open command rejected with. A file open in another
// window is not damaged, so it gets its own message.
function _eoShowOpenError(error) {
  if (_eoIsOpenElsewhere(error)) return _eoAfterOpenFailure(_eoShowOpenElsewhere());
  return _eoAfterOpenFailure(_eoShowOpenFailure(_eoOpenErrorCause(error) || 'openErrorMsg'));
}
window._eoShowOpenError = _eoShowOpenError;

// `told` is the dialog of a failed open. With no editor created for the open,
// it is returned as it is. With one, the page is loaded again once the dialog
// is closed, and what is returned never settles: nothing more runs here.
function _eoAfterOpenFailure(told) {
  if (!_eoLeavingFailedEditor) return told;
  return told.catch(function() {}).then(function() {
    _forceReload();
    return new Promise(function() {});
  });
}
window._eoAfterOpenFailure = _eoAfterOpenFailure;

// A compare or a merge that failed leaves the document as it was, so this
// dialog is the only sign of it.
function _eoShowInsertError(error) {
  return _eoShowOpenFailure(_eoOpenErrorCause(error) || 'insertFailedMsg');
}

// What the backend answers or rejects with when the file is open in another
// window (new_window.rs): two windows saving one file overwrite each other.
var _EO_OPEN_ELSEWHERE = 'open-elsewhere';

function _eoIsOpenElsewhere(error) {
  return String(error) === _EO_OPEN_ELSEWHERE;
}
window._eoIsOpenElsewhere = _eoIsOpenElsewhere;

function _eoShowOpenElsewhere() {
  return window.__TAURI__.dialog.message(
    _t('openElsewhereMsg'),
    { title: _t('openFailed'), kind: 'warning' }
  );
}

// Converting a file reports no progress, so the shell shows an indeterminate
// indicator until the document has reached the page and the editor takes over
// with its own loading mask. Calling it again while visible only updates the text.
function _eoShowOpening(text) {
  var overlay = document.getElementById('opening');
  if (!overlay) return;
  document.getElementById('opening-text').textContent = text || '';
  _eoCloseSettings(false);
  if (overlay.classList.contains('active')) return;
  overlay.classList.add('active');
  // The overlay already catches clicks; inert also stops a focused button
  // from starting a second open on Enter or Space.
  var startScreen = document.getElementById('start-screen');
  if (startScreen) startScreen.inert = true;
  if (document.activeElement && document.activeElement.blur) document.activeElement.blur();
}

function _eoHideOpening() {
  var overlay = document.getElementById('opening');
  if (!overlay) return;
  overlay.classList.remove('active');
  var startScreen = document.getElementById('start-screen');
  // The start screen of a page about to be loaded again takes no clicks.
  if (startScreen) startScreen.inert = _eoLeavingFailedEditor;
  _eoWakeOpeningWaiters();
}

function _eoIsOpening() {
  var overlay = document.getElementById('opening');
  return !!overlay && overlay.classList.contains('active');
}

// Resolved when the indicator goes away: the open in progress has finished,
// with the editor mounted or with the start screen back.
var _eoOpeningWaiters = [];
function _eoOpeningEnded() {
  return new Promise(function(resolve) { _eoOpeningWaiters.push(resolve); });
}

// Wakes every waiter at once. The first to open here sets the indicator before
// the next one looks at it (LocalFileOpen), so that one waits again.
function _eoWakeOpeningWaiters() {
  var waiters = _eoOpeningWaiters;
  _eoOpeningWaiters = [];
  waiters.forEach(function(resolve) { resolve(); });
}

// ── The editor created while its document is converted ──
//
// The editor and the conversion do not need each other until sdkjs asks for
// the document (LocalStartOpen), so an open asks the backend for the document
// and creates the editor at once. The document the editor waits for is
// `converting` until the backend answers, then `arrived` or `failed`.
// LocalStartOpen takes it when it has arrived, and nothing when it failed.
//
// A page has one editor, so at most one document is awaited. It stays here
// after it arrives: the editor created for it never opens a blank document.
var _eoAwaited = null;
// An open failed with its editor already created: see _eoDocumentFailed.
var _eoLeavingFailedEditor = false;

function _eoAwaitDocument(name) {
  var awaited = { name: name, state: 'converting', editorCreated: false };
  awaited.arrival = new Promise(function(resolve) { awaited.arrive = resolve; });
  _eoAwaited = awaited;
  return awaited;
}

// An editor created during the conversion loads behind the page as the open
// left it, the start screen included (index.html, body.editor-behind), so the
// window shows what it showed when the editor was created afterwards.
function _eoSetEditorBehind(behind) {
  if (document.body) document.body.classList.toggle('editor-behind', behind);
}
window._eoSetEditorBehind = _eoSetEditorBehind;

// The editor takes the window, as openEditor does for one it creates with its
// document already here.
function _eoUncoverEditor() {
  _eoSetEditorBehind(false);
  var startScreen = document.getElementById('start-screen');
  if (startScreen) startScreen.classList.add('hidden');
  _eoHideOpening();
}

function _eoDocumentArrived(awaited, pending) {
  window._pendingFileData = pending;
  awaited.state = 'arrived';
  if (awaited.editorCreated) _eoUncoverEditor();
  awaited.arrive();
}

// Without an editor yet, the page is as it was before the open. With one, the
// editor is removed from behind the page, which looks as after any failed
// open but has loaded an editor: _eoAfterOpenFailure loads it again.
function _eoDocumentFailed(awaited) {
  awaited.state = 'failed';
  if (!awaited.editorCreated) {
    if (_eoAwaited === awaited) _eoAwaited = null;
    return;
  }
  _eoLeavingFailedEditor = true;
  _eoRemoveFrames();
  _eoSetEditorBehind(false);
}

// Asks the backend for the document of `file`, { token, name }, and creates
// its editor meanwhile, once the font cache is settled. Resolves once the
// document has reached the page; rejects with what the backend rejected with.
// The answer is listened for first, so a refusal that is already here when
// the fonts are settled creates no editor.
function _eoOpenWithEditor(file, openId) {
  var awaited = _eoAwaitDocument(file.name);
  var asked = invoke(_eoOpenCommandForPath(file.name), { token: file.token, openId: openId });
  var answered = asked.then(function(b64data) {
    _eoOpenPhases.mark('result');
    _eoDocumentArrived(awaited, { data: b64data, path: file.name, name: file.name });
  }, function(error) {
    _eoDocumentFailed(awaited);
    throw error;
  });
  _eoWaitForFonts().then(function() {
    if (awaited.state === 'failed') return;
    window._openEditor(_eoDocTypeForPath(file.name), awaited);
  });
  return answered;
}
window._eoOpenWithEditor = _eoOpenWithEditor;

// A function replacement, so a file name containing "$&" is inserted as is.
function _eoOpeningFileText(path) {
  var name = String(path || '').replace(/\\/g, '/').split('/').pop();
  return _t('openingFile').replace('{name}', function() { return name; });
}

// The font cache may still be building when the page loads (fonts_state.rs).
// sdkjs reads AllFonts.js once, when the editor loads, so the editor waits
// for the final list instead of loading the bundled one. Failed opens it with
// the bundled list, as before. One promise for every caller.
var _eoFontsSettled = null;
function _eoWaitForFonts() {
  if (!_eoFontsSettled) _eoFontsSettled = _eoAskFontsStatus();
  return _eoFontsSettled;
}

// Listens first and asks second, so a "fonts-ready" sent in between is not lost.
async function _eoAskFontsStatus() {
  var settle;
  var settledByEvent = new Promise(function(resolve) { settle = resolve; });
  try {
    await listen('fonts-ready', function(event) { settle(event.payload); });
    var status = await invoke('fonts_status');
    if (status !== 'pending') return status;
  } catch(e) {
    window._eoLog('[EO] fonts: status unavailable, opening without waiting: ' + (e.message || e));
    return 'failed';
  }
  window._eoLog('[EO] fonts: cache is being built, the editor waits for it');
  var settledStatus = await _eoWithFontsNotice(settledByEvent);
  window._eoLog('[EO] fonts: ' + settledStatus);
  return settledStatus;
}

// Over the start screen while the cache builds. An open already under way
// keeps its own text, and the overlay stays up for it afterwards.
async function _eoWithFontsNotice(settled) {
  var notice = _t('preparingFonts');
  if (!_eoIsOpening()) _eoShowOpening(notice);
  var status = await settled;
  var text = document.getElementById('opening-text');
  if (text && text.textContent === notice) _eoHideOpening();
  return status;
}

window._eoShowOpening = _eoShowOpening;
window._eoWaitForFonts = _eoWaitForFonts;
window._eoHideOpening = _eoHideOpening;
window._eoOpeningFileText = _eoOpeningFileText;

// Which editor a path belongs to. Shared with index.html so the start screen,
// the reopen-after-reload path and the recent files list all agree.
function _eoDocTypeForPath(path) {
  var ext = String(path || '').split('.').pop().toLowerCase();
  var cell = ['xlsx', 'xls', 'xlsm', 'xltx', 'xltm', 'xlsb', 'ods', 'ots', 'fods', 'csv'];
  var slide = ['pptx', 'ppt', 'pptm', 'ppsx', 'ppsm', 'potx', 'potm', 'odp', 'otp', 'fodp'];
  if (cell.indexOf(ext) !== -1) return 'cell';
  if (slide.indexOf(ext) !== -1) return 'slide';
  if (ext === 'pdf') return 'pdf';
  return 'word';
}
window._eoDocTypeForPath = _eoDocTypeForPath;

// The formats Ctrl+S writes back to the same path: SAVE_IN_PLACE_EXTENSIONS
// in src-tauri/src/file_dialogs.rs. Any other (a .doc, a .dotx, an .xlsm, a
// .fodt) goes through Save As, so a legacy, template or macro file is never
// overwritten with content of another format under its own name.
var _EO_SAVE_IN_PLACE = [
  'docx', 'odt', 'rtf', 'txt', 'xlsx', 'ods', 'csv', 'pptx', 'odp', 'pdf'
];
function _eoSavesInPlace(name) {
  var ext = String(name || '').split('.').pop().toLowerCase();
  return _EO_SAVE_IN_PLACE.indexOf(ext) !== -1;
}

// What save_file_as answers when the open document stays where it was (an
// Export, a PDF, a template): SAVED_COPY in src-tauri/src/file_ops.rs.
var _EO_SAVED_COPY = 'copy';

// The x2t format ids the editor saves to, by extension.
var _EO_FORMAT_EXTENSIONS = {
  65: 'docx', 66: 'doc', 67: 'odt', 68: 'rtf', 69: 'txt', 76: 'dotx',
  129: 'pptx', 130: 'ppt', 131: 'odp', 135: 'potx',
  257: 'xlsx', 258: 'xls', 259: 'ods', 260: 'csv', 262: 'xltx',
  513: 'pdf'
};

function _eoFormatOfExtension(ext) {
  for (var format in _EO_FORMAT_EXTENSIONS) {
    if (_EO_FORMAT_EXTENSIONS[format] === ext) return Number(format);
  }
  return null;
}

// Export (File > Export) writes a copy. The editor calls LocalFileSave from
// within asc_DownloadAs, before it returns, so editor-patches.js marks the
// request for the length of that call only: a save the editor does not start
// then is never taken for an Export.
var _eoExportRequested = false;

function _eoRequestExport(download) {
  _eoExportRequested = true;
  try {
    download();
  } finally {
    _eoExportRequested = false;
  }
}
window._eoRequestExport = _eoRequestExport;

// The name a document with no file yet stands for in Save As: the backend
// knows the format it was created in (new_document_format.rs). Null when it
// does not say.
async function _eoNewDocumentFileName() {
  try {
    var ext = await invoke('unsaved_document_extension');
    return ext ? 'new.' + ext : null;
  } catch(e) {
    return null;
  }
}

// The format Save As starts on in its panel (editor-patches.js): the one the
// document is saved in, else the one Save As would propose for it.
async function _eoProposedSaveFormat() {
  var docType = window.AscDesktopEditor._currentDocType || 'word';
  var current = await invoke('current_document');
  var name = current ? current.name : await _eoNewDocumentFileName();
  var filters = _eoSaveAsFilters(docType, null, name, true);
  return _eoFormatOfExtension(filters[0].extensions[0]);
}
window._eoProposedSaveFormat = _eoProposedSaveFormat;

// The templates Save As writes: TEMPLATE_EXTENSIONS in
// src-tauri/src/file_dialogs.rs.
var _EO_TEMPLATES = ['dotx', 'xltx', 'potx'];

function _eoFamilyFormat(docType) {
  if (docType === 'cell') return 'xlsx';
  if (docType === 'slide') return 'pptx';
  return 'docx';
}

// What Save As proposes for a document Ctrl+S cannot write back: a template
// keeps its own format, anything else (a .doc, a .dotm) gets its family's.
function _eoProposedFormat(docType, name) {
  var ext = String(name || '').split('.').pop().toLowerCase();
  if (_EO_TEMPLATES.indexOf(ext) !== -1) return ext;
  return _eoFamilyFormat(docType);
}

// Files reach the backend only as the tokens it handed out (path_grants.rs).
// What the editor holds for a granted file is this name, which keeps the
// file's extension for sdkjs and goes back to the bridge whenever the editor
// asks for the file.
var EO_GRANT_PREFIX = 'eo-grant:';

// Paths the editor got from a dialog that writes them into the document,
// with the token the same choice was granted under.
var _eoReferenceTokens = {};

function _eoEditorFileName(file) {
  if (file.path) {
    _eoReferenceTokens[file.path] = file.token;
    return file.path;
  }
  return EO_GRANT_PREFIX + file.token + '/' + file.name;
}

function _eoGrantToken(name) {
  if (typeof name !== 'string') return null;
  if (name.indexOf(EO_GRANT_PREFIX) === 0) {
    return name.slice(EO_GRANT_PREFIX.length).split('/')[0];
  }
  return _eoReferenceTokens[name] || null;
}

// A file the editor names without a token, such as an external reference
// saved in the document: the user locates it, starting from its name.
async function _eoInsertToken(name) {
  var token = _eoGrantToken(name);
  if (token) return token;
  if (typeof name !== 'string' || /^https?:\/\//i.test(name)) return null;
  var located = await invoke('locate_linked_file', {
    title: _t('locateLinkedFile'),
    name: name.replace(/\\/g, '/').split('/').pop()
  });
  return located ? located.token : null;
}

async function _eoConvertForInsert(name) {
  var token = await _eoInsertToken(name);
  if (!token) return null;
  return invoke('convert_for_insert', { token: token });
}

function _eoInsertInto(file, handler, oOptions, label) {
  _eoConvertForInsert(file).then(function(result) {
    if (!result) return;
    var ref = _getEditor();
    if (ref.ew && ref.ew[handler]) {
      ref.ew[handler]('', result.data, result.data.length, result.images || {}, oOptions);
    }
  }).catch(function(e) {
    window._eoLog('[EO] ' + label + ' error: ' + (e.message || e));
    _eoShowInsertError(e).catch(function(){});
  });
}

async function _eoPickDocument() {
  return invoke('pick_document', { documents: _t('documents'), all: _t('all') });
}

// The start screen's Edit PDF. The filter's name is the format's own name,
// as in Save As for a PDF. Whatever is chosen opens as Open would open it.
async function _eoEditPdf() {
  var file = await invoke('pick_pdf', { pdfLabel: 'PDF', all: _t('all') });
  if (!file) return;
  await window.AscDesktopEditor.LocalFileOpen(file);
}
window._eoEditPdf = _eoEditPdf;

// Kept across the reload that switches documents; the token outlives it.
function _eoSetPendingOpen(file) {
  if (!file || !file.token) return;
  localStorage.setItem('eo-pending-open', JSON.stringify({ token: file.token, name: file.name }));
}

// With a document open, another file opens in a new window: a new process of
// the app with the file as its launch argument, as a double click on it does.
// The backend answers 'already-open' for the open document itself and
// 'open-elsewhere' for a file another window has open, as two windows saving
// one file would overwrite each other.
// A template the system handed over (file.newDocument) starts a new document
// there instead (new_document_in_new_window).
async function _eoOpenInNewWindow(file) {
  var command = file.newDocument ? 'new_document_in_new_window' : 'open_in_new_window';
  var result;
  try {
    result = await invoke(command, { token: file.token });
  } catch (e) {
    window._eoLog('[EO] open in new window failed: ' + (e.message || e));
    await _eoShowNewWindowError();
    return;
  }
  if (result === 'already-open') {
    window._eoLog('[EO] open in new window: the chosen file is the open document');
    return;
  }
  if (_eoIsOpenElsewhere(result)) {
    window._eoLog('[EO] open in new window: the chosen file is open in another window');
    await _eoShowOpenElsewhere();
  }
}

function _eoShowNewWindowError() {
  return window.__TAURI__.dialog.message(
    _t('openNewWindowFailedMsg'),
    { title: _t('openFailed'), kind: 'error' }
  );
}

// A file opens in this window only with no document in it and none on its
// way: otherwise in a new one.
function _eoOpensHere() {
  if (window.AscDesktopEditor._currentDocType) return false;
  return !_eoLeavingPage;
}

// The editor's recent list names entries by path. The backend's own list
// gives the token for that path.
async function _eoOpenRecent(path) {
  var state = await invoke('recent_files_state').catch(function() { return null; });
  var files = (state && state.files) || [];
  var match = files.filter(function(file) { return file.path === path; })[0];
  if (!match) {
    window._eoLog('[RECENT] entry no longer listed');
    return;
  }
  window.AscDesktopEditor.LocalFileOpen({ token: match.token, name: match.name });
}

// Markdown opens in its own page (src/markdown/), never in an editor: x2t
// does not write Markdown back faithfully. MARKDOWN_EXTENSIONS in
// src-tauri/src/markdown.rs and src/markdown/markdown-text.js must match
// (scripts/test-bridge-markdown.mjs checks it).
var _EO_MARKDOWN_EXTENSIONS = ['md', 'markdown'];
var EO_MARKDOWN_PAGE = 'markdown/markdown.html';

function _eoIsMarkdownPath(name) {
  var text = String(name || '');
  if (text.indexOf('.') === -1) return false;
  return _EO_MARKDOWN_EXTENSIONS.indexOf(text.split('.').pop().toLowerCase()) !== -1;
}
window._eoIsMarkdownPath = _eoIsMarkdownPath;

// Set once another page is about to replace this one: the Markdown page, or
// this page loaded again to recover a document. No opening indicator shows
// that, so from then on nothing opens here (_eoOpensHere).
var _eoLeavingPage = false;

// What the Markdown page is to open goes in its address, one key and value,
// which the page reads and takes out at once (markdown.js, takePending). Not
// in localStorage: on WebKitGTK, with another process of the app open, the
// page did not see what the start screen had just written there.
function _eoGoToMarkdownPage(key, value) {
  _eoLeavingPage = true;
  window.location.href = EO_MARKDOWN_PAGE + '?' + key + '=' + encodeURIComponent(value);
}

// From the start screen, where no document is open.
function _eoOpenMarkdown(file) {
  _eoGoToMarkdownPage('token', file.token);
}
window._eoOpenMarkdown = _eoOpenMarkdown;

// The start screen's New Markdown: the page starts an empty document.
function _eoNewMarkdown() {
  _eoGoToMarkdownPage('new', '1');
}
window._eoNewMarkdown = _eoNewMarkdown;

// The start screen's Recover for a Markdown document (recovery.rs, "Markdown
// sessions"): the page loads it by its folder's id.
function _eoRecoverMarkdown(id) {
  _eoGoToMarkdownPage('recover', id);
}
window._eoRecoverMarkdown = _eoRecoverMarkdown;

// The start screen's Recover for any other document: the page loads again and
// mounts the editor for it (editor-patches.js, checkPendingRecoverId).
function _eoRecoverInEditor(id) {
  _eoLeavingPage = true;
  localStorage.setItem('eo-pending-recover-id', id);
  window.location.reload();
}
window._eoRecoverInEditor = _eoRecoverInEditor;

// A PDF is read as it is by open_pdf; everything else is converted by open_file.
function _eoOpenCommandForPath(name) {
  return _eoDocTypeForPath(name) === 'pdf' ? 'open_pdf' : 'open_file';
}
window._eoOpenCommandForPath = _eoOpenCommandForPath;

window.addEventListener('error', function(e) {
  window._eoLog('[JS-ERROR]', _eoDescribeErrorEvent(e));
});
window.addEventListener('unhandledrejection', function(e) {
  window._eoLog('[JS-REJECT]', e.reason || 'unknown');
});

// What the content security policy blocked, without the full address: the
// scheme and host say which rule fired, a path could name the user's files.
function _eoLogCspViolation(e) {
  var blocked = String(e.blockedURI || '');
  var origin = blocked.split('/').slice(0, 3).join('/');
  window._eoLog('[CSP] blocked ' + (e.effectiveDirective || e.violatedDirective) +
    ' ' + origin + ' source=' + _eoSafeSource(e.sourceFile) + ':' + (e.lineNumber || 0));
}
window._eoLogCspViolation = _eoLogCspViolation;
window.addEventListener('securitypolicyviolation', _eoLogCspViolation);
var _origConsoleError = console.error;
console.error = function() {
  var parts = [];
  for (var i = 0; i < arguments.length; i++) {
    parts.push(_eoFormatLogValue(arguments[i]));
  }
  window._eoLog('[CONSOLE-ERROR] ' + parts.join(' '));
  _origConsoleError.apply(console, arguments);
};

function _findEditorWindow(win) {
  try { if (win.AscCommon) return win; } catch(e) {}
  for (var i = 0; i < win.frames.length; i++) {
    var found = _findEditorWindow(win.frames[i]);
    if (found) return found;
  }
  return null;
}

function _eoBaseName(path) {
  if (!path) return null;
  return path.replace(/\\/g, '/').split('/').pop();
}

// The spreadsheets x2t converts with its ODF reader. sdkjs reads their
// columns by the eoOdfSource mark of the editor
// (patches/sdkjs/0008-ods-column-without-style-default-width.patch).
function _eoIsOdfSheet(name) {
  var ext = String(name || '').split('.').pop().toLowerCase();
  return ['ods', 'ots', 'fods'].indexOf(ext) !== -1;
}

function _eoBytesToB64(data) {
  if (typeof data === 'string') return btoa(data);
  var bytes = new Uint8Array(data);
  var binary = '';
  for (var i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]);
  return btoa(binary);
}

// Opens the recovery session for the document that just went into the editor.
// The bytes handed over are the ones openDocument received, because that is
// what a recovery replays the changes on top of: everything the editor did
// afterwards is already inside those changes.
// `source`: the file a document with no file of its own came from (a blank,
// a template), kept so a recovered one is read the same way.
function _recoveryBegin(b64data, name, path, source) {
  invoke('recovery_begin', {
    name: name || _eoBaseName(path) || 'Untitled',
    docType: window.AscDesktopEditor._currentDocType || 'word',
    data: b64data,
    source: source || null
  }).catch(function(e) {
    window._eoLog('[RECOVER] begin failed: ' + ((e && e.message) || e));
  });
}

// How many changes the current document was recovered with; 0 when it was
// opened normally. It lives in the host frame's module scope on purpose: the
// editor iframe gets its own AscDesktopEditor, but that object is a shallow
// copy of this one (editor-patches.js), so both hold the very same functions
// and both close over this variable. Setting it answers the editor's question
// whichever of the two objects it asks.
var _eoOpenChangesCount = 0;

// Recovery replays a document's unsaved changes through the editor's OWN open
// pipeline, the way the desktop shell does: the changes are ENQUEUED into
// CollaborativeEditing.m_aChanges before openDocument runs, and openDocument
// applies them inside onDocumentContentReady (silent mode, recalculate,
// repaint, release the load lock, close the block action). Applying them by
// hand after the open instead lands them on the model but never redraws the
// canvas and leaves the load lock open.
//
// Enqueue is safe before the document is loaded: it only pushes onto an array
// (Add_Changes). The count has to be answerable before the open too, so the
// editor's first modified check sees a non-zero value.
function _recoveryEnqueue(ref, recovery) {
  var changes = (recovery && recovery.changes) || [];
  try {
    _eoOpenChangesCount = changes.length;
    // The iframe holds its own copy of AscDesktopEditor; point its count
    // getter at the live one before the editor asks.
    try {
      if (ref.ew && ref.ew.AscDesktopEditor) {
        ref.ew.AscDesktopEditor.LocalFileGetOpenChangesCount =
          window.AscDesktopEditor.LocalFileGetOpenChangesCount;
      }
    } catch(e) {}
    // True is the editor's default; set it here so a stale instance still lets
    // openDocument apply the queued changes in its pipeline.
    if (ref.editor) ref.editor.isApplyChangesOnOpenEnabled = true;
    if (changes.length && ref.ew.DesktopOfflineAppDocumentApplyChanges) {
      // Enqueues only (Add_Changes -> m_aChanges.push); openDocument applies.
      ref.ew.DesktopOfflineAppDocumentApplyChanges(changes);
    }
  } catch(e) {
    window._eoLog('[RECOVER] enqueue failed: ' + ((e && e.message) || e));
  }
  window._eoLog('[RECOVER] replay n=' + changes.length);
}

// Once the open pipeline has applied the changes, the document holds work that
// is in no file, so it must read as modified: GetOpenChangesCount answers the
// editor's own check, set_document_modified sets the Rust flag that gates the
// close confirmation.
function _recoveryMarkModified(name) {
  try {
    window.AscDesktopEditor._isModified = true;
    _eoMarkUnsavedChanges();
    invoke('set_document_modified', { modified: true }).catch(function(){});
    if (name) invoke('set_window_title', { name: name }).catch(function(){});
  } catch(e) {}
}

// How many times the pending changes are sent after an editor error, and how
// long apart: sdkjs refuses the call while a save or a long action is running.
var _EO_PENDING_CHANGES_TRIES = 10;
var _EO_PENDING_CHANGES_RETRY_MS = 500;

// The logic document of the document editor while it shows the Final or
// Original view of the review, or null. A view is a point of History of its
// own, undone when the view is left.
function _eoReviewViewDocument(api) {
  var logicDocument = api && api.WordControl && api.WordControl.m_oLogicDocument;
  if (!logicDocument || typeof logicDocument.IsViewModeInReview !== 'function') return null;
  if (!logicDocument.IsViewModeInReview()) return null;
  return logicDocument;
}

// Leaves the Final or Original view as its menu does, telling the interface.
// Answers whether the document is out of the view. A failure marks the
// editor: what it shows then may be the view or half of it, never to be
// saved as the document (editor-patches.js reads the mark too).
function _eoLeaveReviewView(api) {
  var logicDocument = _eoReviewViewDocument(api);
  if (!logicDocument) return !api.__eoReviewViewNotLeft;
  try {
    var modes = window.AscDesktopEditor._editorWindow.Asc['c_oAscDisplayModeInReview'];
    logicDocument.SetDisplayModeInReview(modes['Edit'], true);
  } catch(e) {
    window._eoLog('[RECOVER] leaving the review view failed: ' + ((e && e.message) || e));
    api.__eoReviewViewNotLeft = true;
    return false;
  }
  if (!_eoReviewViewDocument(api)) return true;
  window._eoLog('[RECOVER] leaving the review view failed: the document is still in it');
  api.__eoReviewViewNotLeft = true;
  return false;
}

// Whether the editor has changes it has not handed to LocalFileSaveChanges
// yet: the question its own autosave asks before it sends them. The point of
// a review view is never sent: what came before it was sent as it began.
function _eoHasPendingChanges(api) {
  var editorWindow = window.AscDesktopEditor._editorWindow;
  var history = editorWindow && editorWindow.AscCommon && editorWindow.AscCommon.History;
  if (!history || typeof history.Have_Changes !== 'function') return false;
  if (_eoReviewViewDocument(api)) return false;
  return history.Have_Changes(true) === true;
}

// Sends the pending changes with the call the autosave of sdkjs makes, and
// again later while sdkjs refuses it. A PDF has no recovery session.
function _eoSendPendingChanges(api, triesLeft) {
  function sendAgain() {
    _eoSendPendingChanges(api, triesLeft - 1);
  }
  if (window.AscDesktopEditor._currentDocType === 'pdf') return;
  if (!_eoHasPendingChanges(api)) return;
  try {
    api.asc_Save(true);
  } catch(e) {
    window._eoLog('[RECOVER] sending the pending changes failed: ' + ((e && e.message) || e));
  }
  if (!_eoHasPendingChanges(api)) {
    window._eoLog('[RECOVER] pending changes sent after the editor error');
    return;
  }
  if (triesLeft <= 1) {
    window._eoLog('[RECOVER] pending changes not sent after the editor error');
    return;
  }
  setTimeout(sendAgain, _EO_PENDING_CHANGES_RETRY_MS);
}

// After an editor error the document to keep is the one under a review view,
// and the interface no longer lets the user leave the view: the bridge leaves
// it before the pending changes are sent. If it cannot, nothing is sent: the
// recovery session keeps what it had, all of it the document's own.
function _eoKeepDocumentAfterEditingError(api) {
  if (!_eoLeaveReviewView(api)) {
    window._eoLog('[RECOVER] pending changes not sent after the editor error: the review view was not left');
    return;
  }
  _eoSendPendingChanges(api, _EO_PENDING_CHANGES_TRIES);
}

function _eoIsEditingError(id) {
  var editorWindow = window.AscDesktopEditor._editorWindow;
  var errors = editorWindow && editorWindow.Asc && editorWindow.Asc['c_oAscError'];
  return !!errors && !!errors['ID'] && id === errors['ID']['EditingError'];
}

// sdkjs answers an unhandled exception of the editor frame with EditingError
// and view mode, and its autosave skips an editor in view mode. The changes
// it had not sent by then are sent here, once the task of the error has ended.
// The mark on the editor lets the Save as of editor-patches.js leave a review
// view too.
function _eoWatchEditingError(api) {
  function keepDocument() {
    _eoKeepDocumentAfterEditingError(api);
  }
  function onEditorError(id) {
    if (!_eoIsEditingError(id)) return;
    window._eoLog('[RECOVER] editor error: sending the pending changes');
    api.__eoEditingError = true;
    setTimeout(keepDocument, 0);
  }
  if (!api || api.__eoEditingErrorWatched) return;
  if (typeof api.asc_registerCallback !== 'function') return;
  api.__eoEditingErrorWatched = true;
  api.asc_registerCallback('asc_onError', onEditorError);
}

// Whether the document has changes no save has written yet. sdkjs calls
// onDocumentModifiedChanged(false) when a save begins, before LocalFileSave,
// so _isModified is already false when the save reads it. This flag ignores
// that false until the write ends. Undo outside a write also clears it.
var _eoUnsavedChanges = false;

// The saved marker can move before the write. Keep the identity of the
// document and the history point, too: undo and a new edit may reuse an
// index, and another keystroke can extend the point without moving it.
var _eoEditRevision = 0;
var _eoEditingCell = false;
var _eoWrites = new Set();
var _eoSaveSerial = 0;
var _eoLastWrite = null;
var _eoDestination = 0;
var _eoUnwritten = null;
var _eoEndingSave = false;
// Once the point on disk has been replaced by another branch, even the
// SDK's initial index cannot count as clean until a real write succeeds.
var _eoDetachedHistories = new WeakSet();

function _eoHistoryPoint(history, index) {
  var point = history && history.Points && history.Points[index];
  var items = point && point.Items;
  return {
    index: index, point: point, length: items && items.length,
    last: items && items[items.length - 1]
  };
}

function _eoRevision() {
  var ref = _getEditor();
  var history = ref.ew && ref.ew.AscCommon && ref.ew.AscCommon.History;
  return Object.assign(ref, _eoHistoryPoint(history, history && history.Index), {
    edit: _eoEditRevision, history: history
  });
}

function _eoPointStillPresent(history, before) {
  if (before.index == null || before.index < 0 || !history.Points) return true;
  var now = _eoHistoryPoint(history, before.index);
  return !!before.point && before.point === now.point &&
    before.length === now.length && before.last === now.last;
}

// EndSave reaches through the iframe to its current global editor. Check
// the API and History again after every asynchronous dialog or IPC.
function _eoSameEditor(ref) {
  var current = _getEditor();
  return current.ew === ref.ew && current.editor === ref.editor &&
    (current.ew && current.ew.AscCommon && current.ew.AscCommon.History) === ref.history;
}

function _eoEndEditorSave(ref, code) {
  if (!_eoSameEditor(ref) || !ref.ew || !ref.ew.DesktopOfflineAppDocumentEndSave) return false;
  var history = ref.history;
  if (history && ref.savedPoint) {
    // A rejected asc_Save can overwrite LastUserSavedIndex before checking
    // canSave, without ever reaching LocalFileSave. Restore the point
    // captured by the first request, updated only by confirmed writes.
    if (code === 0) {
      ref.savedPoint.confirmed = {
        index: ref.index, point: ref.point, length: ref.length, last: ref.last
      };
      if (_eoDetachedHistories.delete(history)) history.ForceSave = false;
    }
    var saved = ref.savedPoint.confirmed;
    if (!_eoPointStillPresent(history, saved)) _eoDetachedHistories.add(history);
    var detached = _eoDetachedHistories.has(history);
    // ForceSave is also how sdkjs marks a saved point lost to a branch.
    if (detached) history.ForceSave = true;
    if (code === 0) history.UserSavedIndex = detached ? null : saved.index;
    else ref.editor.LastUserSavedIndex = detached ? null : saved.index;
  }
  // The modified report from EndSave concerns the point just saved, not
  // an edit made after the next queued save was requested.
  _eoEndingSave = true;
  try {
    ref.ew.DesktopOfflineAppDocumentEndSave(code);
  } finally {
    _eoEndingSave = false;
  }
  return _eoSameEditor(ref);
}

// A failed write or a copy has no authority to mark this point clean.
// Accept a genuine undo to the saved point, using the same query sdkjs
// makes in the local editors. A successful write removes the guard.
function _eoCanClearModified() {
  if (!_eoUnwritten) return true;
  if (!_eoSameEditor(_eoUnwritten)) {
    _eoUnwritten = null;
    return true;
  }
  var history = _eoUnwritten.history;
  if (!history || _eoDetachedHistories.has(history) || typeof history.Have_Changes !== 'function') return false;
  if (history.Index === _eoUnwritten.index &&
      (!history.Points || history.Points[history.Index] === _eoUnwritten.point)) return false;
  if (history.Have_Changes(undefined, true) !== false) return false;
  _eoUnwritten = null;
  return true;
}

function _eoSameRevision(before) {
  var now = _eoRevision();
  return before.ew === now.ew && before.editor === now.editor &&
    before.edit === now.edit && before.history === now.history &&
    before.index === now.index && before.point === now.point &&
    before.length === now.length && before.last === now.last;
}

// A cell being typed may not be in History yet. Include it in the flag
// Rust checks before it lets a close or Cmd+Q through without asking.
function _eoWatchCellEdit(api) {
  if (!api || api.__eoCellEditWatched || !api.asc_closeCellEditor || !api.asc_registerCallback) return;
  var ew = window.AscDesktopEditor._editorWindow;
  var states = ew && ew.Asc && ew.Asc.c_oAscCellEditorState;
  if (!states) return;
  api.__eoCellEditWatched = true;
  api.asc_registerCallback('asc_onEditCell', function(state) {
    if (state !== states.editStart && state !== states.editEnd) return;
    _eoEditingCell = state === states.editStart;
    _eoEditRevision++;
    _eoReportModified();
  });
}

function _eoReportModified() {
  function report() {
    var modified = window.AscDesktopEditor._isModified || _eoEditingCell;
    // During delivery one counter belongs to print. Any save still in
    // _eoWrites after its counter drops has already applied its result
    // and is only waiting for the backend to acknowledge the release.
    var print = _eoPrintRunning;
    var printOnly = print && print.direct && _eoSavesPending === 1 &&
      (!_eoWrites.size || (print.delivering && print.hasSave));
    if (!modified && (!_eoSavesPending || (printOnly && _eoAtSavedPrintPoint(_eoRevision().history)))) {
      _eoMarkSavedChanges();
    }
    invoke('set_document_modified', { modified: modified }).catch(function(){});
  }
  // sdkjs reports a clean document just before it starts LocalFileSave.
  // Let set_save_pending reach the backend first, with no unguarded gap.
  if (window.AscDesktopEditor._isModified || _eoEditingCell) report();
  else Promise.resolve().then(report);
}

function _eoSetModified(modified) {
  if (!modified && !_eoCanClearModified()) return;
  window.AscDesktopEditor._isModified = modified;
  if (modified) {
    if (!_eoEndingSave) _eoEditRevision++;
    _eoMarkUnsavedChanges();
  }
  _eoReportModified();
}

// The three file commands and write_editor_bin return "ok" on success.
// A missing reply cannot authorize closing or clearing recovery.
function _eoRequireSaveAck(answer) {
  if (answer !== 'ok') throw new Error('save not acknowledged');
}

// Only an acknowledged write of this revision can release a waiting close.
// A changed document needs its recovery log even when the old bytes reached disk.
function _eoWritten(ref, recoverable) {
  if (!_eoSameEditor(ref)) return false;
  // EndSave(0) keeps the saved point at the bytes actually written.
  // Restoring the old point would make undo to it incorrectly look clean.
  var current = _eoSameRevision(ref) && !_eoEditingCell;
  if (current && _eoUnwritten) {
    _eoUnwritten = null;
    _eoSetModified(false);
  }
  if (!_eoEndEditorSave(ref, 0)) return false;
  if (!current || !_eoSameRevision(ref) || _eoEditingCell || window.AscDesktopEditor._isModified) {
    _eoRestoreModified(true);
    return false;
  }
  _eoMarkSavedChanges();
  if (recoverable) invoke('recovery_mark_saved', {}).catch(function(){});
  return true;
}

function _eoMarkUnsavedChanges() {
  _eoUnsavedChanges = true;
}

function _eoMarkSavedChanges() {
  _eoUnsavedChanges = false;
}

// The backend decides from set_document_modified whether an exit asks and
// keeps the recovery folder, and the false sdkjs sends as a save, a save as or
// an export begins reaches it too. sdkjs sends none for a print, which is
// counted when modified (Print). Even a clean Save As must be allowed
// to finish its picker and write. Count each request in both places: each
// one that begins adds one (set_save_pending true) and takes it away when it
// ends (set_save_pending false). Nothing else ends one, in either place.
var _eoSavesPending = 0;

function _eoBeginSave(required) {
  if (!required && !_eoUnsavedChanges) return false;
  _eoSavesPending += 1;
  // Rust issues a unique ID, including across reloads. An old completion
  // cannot remove an operation the next page has started.
  return invoke('set_save_pending', { pending: true }).catch(function(){});
}

function _eoValidPendingId(id) {
  return Number.isSafeInteger(id) && id > 0;
}

// Called after the save's outcome is applied: a failure has already put the
// modified flag back (_eoRestoreModified), so the backend never sees both off.
async function _eoEndSave(begun, requireId) {
  if (!begun) return;
  _eoSavesPending -= 1;
  var id = await begun;
  if (requireId && !_eoValidPendingId(id)) return;
  await invoke('set_save_pending', { pending: false, id: id }).catch(function(){});
}

// The rule app_quit::has_unsaved_changes applies: modified, or any save
// still running. Anything that would drop the document asks
// with this, not with _isModified, which sdkjs clears as a save begins.
function _eoHasUnsavedChanges() {
  return window.AscDesktopEditor._isModified || _eoEditingCell || _eoSavesPending > 0;
}

// Puts the modified mark back, in the JS and in Rust, when something that
// wrote no copy of the document over it reported it as saved.
function _eoRestoreModified(wasModified) {
  if (!wasModified) return;
  _eoMarkUnsavedChanges();
  _eoUnwritten = _eoRevision();
  if (window.AscDesktopEditor._isModified) return;
  window.AscDesktopEditor._isModified = true;
  invoke('set_document_modified', { modified: true }).catch(function(){});
}

// Ends a save that sdkjs started but that left the document where it was (a
// PDF export, a cancelled Save As). EndSave(0) would keep the history index
// sdkjs moved when the save began and report the document as saved. Any other
// code closes the "saving" indicator the same way and restores that index;
// 1 is the code that shows no error message (only 2 does).
function _eoEndSaveKeepingModified(ref, wasModified) {
  if (_eoEndEditorSave(ref, 1)) _eoRestoreModified(wasModified);
}

// Ends a save that failed. The modified mark goes back before the error
// dialog, not after it: sdkjs reported the document as saved when the save
// began, and the title must not lose its mark while the dialog is open.
async function _eoFailSave(ref, err, wasModified) {
  if (!_eoSameEditor(ref)) return;
  _eoRestoreModified(wasModified);
  await window.__TAURI__.dialog.message(
    _eoSaveErrorText(err),
    { title: _t('saveError'), kind: 'error' }
  );
  _eoEndSaveKeepingModified(ref, wasModified);
}

// A print and a save hand the document to the backend in the same file of
// the instance folder (Editor.bin; for a PDF, the pdf_save folder), and x2t
// reads it for both. A save waits for the print to release that input.
var _eoPrintRunning = null;
// Whether the print that runs has already refused another one with a notice.
var _eoPrintBusyTold = false;

// Both the shell and the editor frame capture the shortcut. On Windows the
// desktop message follows the Print icon through Main.onPrint and its guards.
function _eoPrintShortcut(e, frame) {
  if (!(e.ctrlKey || e.metaKey) || e.shiftKey) return;
  if (!_isWindows) {
    if (e.key !== 'p') return;
    e.preventDefault();
    e.stopPropagation();
    window.AscDesktopEditor.Print();
    return;
  }
  if (!e.ctrlKey || e.altKey || e.metaKey || String(e.key).toLowerCase() !== 'p') return;
  e.preventDefault();
  e.stopImmediatePropagation();
  if (e.repeat) return;
  var win = frame || _getEditor().ew;
  if (win && typeof win.on_native_message === 'function') win.on_native_message('file:print');
}
window._eoPrintShortcut = _eoPrintShortcut;

function _eoWindowsPrinters(raw) {
  var rows = typeof raw === 'string' ? JSON.parse(raw) : raw;
  if (!Array.isArray(rows)) throw new Error('Invalid printer list');
  var list = [];
  var current = null;
  rows.forEach(function(row) {
    if (!row || typeof row.Name !== 'string' || !row.Name) throw new Error('Invalid printer name');
    list.push({
      name: row.Name,
      color_supported: !!row.ColorSupported,
      duplex_supported: !!row.DuplexSupported
    });
    if (row.IsDefault === true) current = row.Name;
  });
  return { current: current, list: list };
}
window._eoWindowsPrinters = _eoWindowsPrinters;

function _eoBeginPrint(direct) {
  var print = { direct: direct, delivering: false, hasSave: false };
  print.inputDone = new Promise(function(resolve) { print.releaseInput = resolve; });
  print.ended = new Promise(function(resolve) { print.end = resolve; });
  _eoPrintRunning = print;
  _eoPrintBusyTold = false;
  window.AscDesktopEditor._isPrinting = true;
  return print;
}

function _eoEndPrint(print) {
  _eoPrintRunning = null;
  window.AscDesktopEditor._isPrinting = false;
  if (!print.delivering) print.releaseInput();
  print.end();
}

async function _eoWaitForPrint() {
  var print = _eoPrintRunning;
  if (!print) return;
  // LocalFileSave has already reserved its own pending ID. It owns the
  // SDK save result even if it finishes before the printer responds.
  print.hasSave = true;
  if (!print.delivering) window._eoLog('[SAVE] waiting for print input');
  await print.inputDone;
}

// Require the editor and the user history to agree, with no lost saved point.
function _eoAtSavedPrintPoint(history) {
  return !window.AscDesktopEditor._isModified && !_eoUnwritten &&
    history && !_eoDetachedHistories.has(history) &&
    typeof history.Is_UserSaveMode === 'function' && history.Is_UserSaveMode() &&
    typeof history.Have_Changes === 'function' && history.Have_Changes(undefined, true) === false;
}

// Tells sdkjs how a print ended, the way a save is ended, and puts back the
// modified mark a print that went well would otherwise take away. A later
// save has its own EndSave and must never get a second one from this job.
function _eoReportPrintEnd(ref, code, wasModified) {
  if (_eoPrintRunning.hasSave || _getEditor().editor !== ref.editor) return;
  if (_isWindows) {
    var current = _eoRevision();
    var history = current.history;
    var atSavedPoint = !_eoWrites.size && _eoAtSavedPrintPoint(history);
    if (!_eoEditingCell && atSavedPoint) {
      _eoMarkSavedChanges();
    } else if (_eoEditingCell && atSavedPoint && wasModified && (_eoUnsavedChanges || _eoPrintRunning.direct)) {
      // Undo reached the saved point, but a cell edit is still pending.
      // Keep the unsaved flag and tell the backend it is modified until
      // the editor reports whether the user committed or cancelled it.
      _eoMarkUnsavedChanges();
      _eoReportModified();
    } else {
      _eoRestoreModified(wasModified || _eoUnsavedChanges);
    }
    // Print bypasses asc_Save, but EndSave on error still restores its index.
    if (code && history) current.editor.LastUserSavedIndex = history.UserSavedIndex;
    _eoEndEditorSave(current, code);
    return;
  } else if (ref.ew && ref.ew.DesktopOfflineAppDocumentEndSave) {
    ref.ew.DesktopOfflineAppDocumentEndSave(code);
  }
  if (code === 0) _eoRestoreModified(wasModified);
}

// Only time the wait for a native ID once the PDF is ready. A late ID
// still belongs to this job, but must never start a delivery.
async function _eoConfirmPrintRegistration(print, begun) {
  var timer;
  try {
    var timeout = new Promise(function(resolve, reject) {
      timer = setTimeout(function() {
        print.registrationTimedOut = true;
        reject(new Error('Print registration timed out'));
      }, 5000);
    });
    var id = await Promise.race([begun, timeout]);
    if (!_eoValidPendingId(id)) throw new Error('Print registration failed');
  } finally {
    clearTimeout(timer);
  }
}

// A second print would write over the PDF the first one is still printing,
// so it is refused. The notice comes once per print: a held Ctrl+P asks again
// many times a second.
async function _eoRefusePrint() {
  if (_eoPrintBusyTold) return;
  _eoPrintBusyTold = true;
  window._eoLog('[EO] Print: refused, another print is running');
  try {
    await window.__TAURI__.dialog.message(_t('printBusyMsg'), { title: _t('printBusy'), kind: 'info' });
  } catch(dialogErr) {
    window._eoLog('[EO] Print: notice dialog failed: ' + dialogErr);
  }
}

// Save as and Export are refused in the Final and Original views of the
// review, as every save there. Without this nothing happened; the notice says
// how to go back to the markup.
async function _eoTellSaveRefusedInReviewView() {
  window._eoLog('[EO] Save as or Export refused in a review view');
  try {
    await window.__TAURI__.dialog.message(_t('reviewViewSaveMsg'), { title: _t('reviewViewSave'), kind: 'info' });
  } catch(dialogErr) {
    window._eoLog('[EO] review view notice failed: ' + dialogErr);
  }
}
window._eoTellSaveRefusedInReviewView = _eoTellSaveRefusedInReviewView;

// After an editor error Save as and Export write the document under a review
// view; when the view cannot be left they write nothing, and say so.
async function _eoTellReviewViewNotLeft() {
  window._eoLog('[SAVE] Save as or Export refused after the editor error: the review view was not left');
  try {
    await window.__TAURI__.dialog.message(_t('reviewViewNotLeftMsg'), { title: _t('saveError'), kind: 'error' });
  } catch(dialogErr) {
    window._eoLog('[SAVE] review view error dialog failed: ' + dialogErr);
  }
}
window._eoTellReviewViewNotLeft = _eoTellReviewViewNotLeft;

// Without this a failed print looks like nothing happened.
async function _eoTellPrintFailed(error, invalidCopies, invalidSelection) {
  try {
    var message = _eoIsFontCacheError(error) ? _t('pdfFontsErrorMsg') : _t('printErrorMsg');
    if (invalidSelection || error === 'invalid-print-page-range') message = _t('printSelectionError');
    await window.__TAURI__.dialog.message(
      invalidCopies ? _t('printCopiesError') : message,
      { title: _t('printError'), kind: 'error' }
    );
  } catch(dialogErr) {
    window._eoLog('[EO] Print: error dialog failed: ' + dialogErr);
  }
}

// `next`, when given, is the page to load instead of this one.
function _eoRemoveFrames() {
  var iframes = document.querySelectorAll('iframe');
  for (var i = 0; i < iframes.length; i++) iframes[i].remove();
}

function _forceReload(next) {
  window.onbeforeunload = null;
  _eoRemoveFrames();
  // The document is being dropped on purpose here: it was unmodified, or the
  // user answered the discard dialog. Ending the session keeps a deliberate
  // close from coming back as a crash offer on the next start.
  return invoke('recovery_end', { discard: true })
    .catch(function(){})
    .then(function() { return invoke('set_document_modified', { modified: false }); })
    .catch(function(){})
    // The process outlives the page: without this, other windows would still
    // be told the file is open here.
    .then(function() { return invoke('close_document'); })
    .catch(function(){})
    .finally(function() {
      if (next) window.location.href = next;
      else window.location.reload();
    });
}

// Note lines (#42), a toggle. The horizontal rules above the notes come from
// special notes in the file itself and no editor setting reaches them, so the
// Rust side edits word/footnotes.xml and word/endnotes.xml in the .docx on disk
// (both the separator and the continuationSeparator of each) and the document
// is reopened from there.
//
// Because the surgery happens on disk, anything still only in the editor would
// be written over it by the next save. The order is therefore: refuse while the
// document is modified, operate, reopen.
//
// Refusing rather than saving first is deliberate. LocalFileSave is awaitable
// here, but it also reports the end of a save to sdkjs with
// DesktopOfflineAppDocumentEndSave, which sdkjs expects to answer a save IT
// started; calling it from a save the editor never began puts the editor's own
// state at odds with ours.
//
// One entry, both directions. Taking the lines away and never giving them back
// would be a trap, so the entry is a toggle: it asks the file which state it is
// in first (an inspection that writes nothing) and then offers the move that
// state allows, removing the lines or putting them back. The menu label stays
// the same noun either way, which is why the confirmation has to say which of
// the two is about to happen.
//
// The full order is: refuse while modified, inspect, confirm, operate, reopen.
// The confirmation carries the documentation of the action, for the reason given
// where it is raised.
async function _eoRemoveNoteSeparator() {
  var dialog = window.__TAURI__.dialog;
  function _tell(key) {
    return dialog.message(_t(key), { title: _t('noteSeparator'), kind: 'info' });
  }

  if (_eoHasUnsavedChanges()) {
    await _tell('noteSeparatorSaveFirst');
    return;
  }

  async function _act(action) {
    try {
      var code = await invoke('remove_note_separator', { action: action });
      window._eoLog('[EO] note separator ' + action + ': ' + code);
      return code;
    } catch(e) {
      window._eoLog('[EO] note separator ' + action + ' failed: ' + (e.message || e));
      return null;
    }
  }

  // Messages for everything that is not a state the toggle can act on, shared
  // by the inspection and by the two actions: a document can stop being
  // operable between the question and the answer.
  var messages = {
    no_notes: 'noteSeparatorNoNotes',
    not_docx: 'noteSeparatorNotDocx',
    no_file: 'noteSeparatorNoFile',
    already_removed: 'noteSeparatorAlready',
    already_present: 'noteSeparatorAlreadyPresent'
  };

  var state = await _act('inspect');
  if (state !== 'present' && state !== 'removed') {
    await _tell(messages[state] || 'noteSeparatorFailed');
    return;
  }

  // The File menu entry is a short noun ("Note lines") so that it lines up
  // with its neighbours instead of running over them, and a noun does not say
  // what clicking it does. This dialog does: it spells out which way the lines
  // are about to go, and (for the removal) that the change lands in the file on
  // disk rather than in the editor, which is worth a confirmation on its own.
  var removing = state === 'present';
  var confirmed = await dialog.confirm(
    _t(removing ? 'noteSeparatorConfirm' : 'noteSeparatorConfirmRestore'),
    { title: _t('noteSeparator'), kind: 'warning' });
  if (!confirmed) return;

  var code = await _act(removing ? 'remove' : 'restore');

  if (code === 'removed' || code === 'restored') {
    // Same reopen the document switch uses: the editor holds the document it
    // parsed at open time, and only a fresh open shows the edited file.
    var file = await invoke('current_document').catch(function() { return null; });
    _eoSetPendingOpen(file);
    _forceReload();
    return;
  }

  await _tell(messages[code] || 'noteSeparatorFailed');
}
window._eoRemoveNoteSeparator = _eoRemoveNoteSeparator;

// Which filters the Save As dialog offers. Pulled out of LocalFileSave so the
// Linux branch below can be reasoned about (and exercised) on its own.
//
// On Linux the GTK dialog never reports back which filter the user picked:
// rfd reads only gtk_file_chooser_get_filename and drops the filter, and
// tauri-plugin-dialog's save returns the bare path (verified against rfd 0.16
// and tauri-plugin-dialog 2.7.1). A dropdown listing every format therefore
// offers a choice we cannot honour, and picking PDF while typing a name with
// no extension wrote a .docx instead (#34). So on Linux the generic Save As
// offers exactly one filter, the format the document already is, and the
// dialog stops promising anything it cannot deliver. Choosing a different
// format there goes through the editor's own Save As submenu, which passes
// fileType and takes the requestedExt branch.
//
// Windows and macOS keep the full list: their dialogs append the extension of
// the selected type themselves, so the choice does survive.
//
// The save panel of macOS shows no list of types and refuses a name whose
// extension is not one of them: there the format picked comes first and the
// others follow, so an extension typed in the name still decides.
function _eoSaveAsFilters(docType, requestedExt, currentName, isLinux, isMac) {
  var byDocType = {
    cell: [
      { name: 'Excel', extensions: ['xlsx'] },
      { name: 'OpenDocument Spreadsheet', extensions: ['ods'] },
      { name: 'CSV', extensions: ['csv'] },
      { name: 'Excel template', extensions: ['xltx'] },
      { name: 'PDF', extensions: ['pdf'] },
    ],
    slide: [
      { name: 'PowerPoint', extensions: ['pptx'] },
      { name: 'OpenDocument Presentation', extensions: ['odp'] },
      { name: 'PowerPoint template', extensions: ['potx'] },
      { name: 'PDF', extensions: ['pdf'] },
    ],
    word: [
      { name: 'Word', extensions: ['docx'] },
      { name: 'OpenDocument Text', extensions: ['odt'] },
      { name: 'Rich Text', extensions: ['rtf'] },
      { name: _t('plainText'), extensions: ['txt'] },
      { name: 'Word template', extensions: ['dotx'] },
      { name: 'PDF', extensions: ['pdf'] },
    ]
  };
  var all = byDocType[docType] || byDocType.word;

  // The editor already said which format it wants: one filter, and the
  // auto-append below has nothing to guess.
  if (requestedExt) {
    var picked = {
      name: requestedExt === 'pdf' ? 'PDF' : requestedExt.toUpperCase(),
      extensions: [requestedExt]
    };
    if (!isMac) return [picked];
    var others = all.filter(function(filter) { return filter.extensions[0] !== requestedExt; });
    return [picked].concat(others);
  }

  // The format the document already is, falling back to the doc type's default
  // when the file was never saved or is of a legacy type Save As does not
  // offer to write back (a .doc or an .xls, say).
  var currentExt = (currentName || '').split('.').pop().toLowerCase();
  var match = null;
  for (var i = 0; i < all.length; i++) {
    if (all[i].extensions[0] === currentExt) { match = all[i]; break; }
  }
  if (isLinux) return [match || all[0]];
  if (!match) return all;
  // The first filter is the one the dialog starts on.
  return [match].concat(all.filter(function(filter) { return filter !== match; }));
}

// The address of the open document's images, which carries its key: what
// tells one open document from the next in the same editor.
function _eoOpenDocumentUrl(ref) {
  var urls = ref && ref.ew && ref.ew.AscCommon && ref.ew.AscCommon.g_oDocumentUrls;
  return urls ? urls.documentUrl : null;
}

// The backend refuses a PDF it cannot make with the user's fonts and starts
// its error with this, so the dialog can say why.
function _eoIsFontCacheError(error) {
  var text = (error && error.message) || String(error);
  return text.indexOf('font-cache-unavailable') === 0;
}

// "Add spell check language…" on the start screen. The dialog opens in the
// backend (dictionary_import.rs); errors come back as "dictionary-<code>: <detail>".
var _EO_IMPORT_MESSAGES = {
  'not-a-pair': 'languageNotAPair',
  'names-differ': 'languageNamesDiffer',
  'bad-name': 'languageBadName',
  'not-a-dictionary': 'languageNotADictionary',
  'unknown-language': 'languageUnknown',
  'busy': 'languageBusy'
};

// sdkjs's language table (AscCommon.spellcheckGetLanguages) is compiled into
// the editor bundles, and the start screen has no editor loaded. The build
// writes the table's folder names to this file (scripts/spell-languages.mjs).
var _EO_SPELL_LANGUAGES_URL = 'spell-languages.json';

function _eoTableNames(table) {
  var names = [];
  for (var lcid in table) {
    names.push(table[lcid] && table[lcid].name);
  }
  return names;
}

async function _eoSpellLanguages() {
  var ew = window.AscDesktopEditor && window.AscDesktopEditor._editorWindow;
  var common = ew && ew.AscCommon;
  if (common && typeof common.spellcheckGetLanguages === 'function') {
    return _eoTableNames(common.spellcheckGetLanguages());
  }
  var response = await fetch(_EO_SPELL_LANGUAGES_URL);
  // A missing asset is answered with index.html, which fails to parse here.
  var names = JSON.parse(await response.text());
  if (!Array.isArray(names)) throw new Error('no language list in ' + _EO_SPELL_LANGUAGES_URL);
  return names;
}

// The folder names the spell checker offers languages for (fr_FR, en_US…).
// The backend installs a dictionary under one of these. Codes, never paths.
async function _eoKnownLanguages() {
  var names;
  try {
    names = await _eoSpellLanguages();
  } catch (e) {
    window._eoLog('[SPELL] language table unreadable: ' + ((e && e.message) || e));
    return [];
  }
  var known = [];
  names.forEach(function(name) {
    if (typeof name !== 'string' || name === '') return;
    if (known.indexOf(name) !== -1) return;
    known.push(name);
  });
  return known.sort();
}

function _eoImportError(error) {
  var text = (error && error.message) || String(error);
  var match = /^dictionary-([a-z-]+): ([\s\S]*)$/.exec(text);
  if (!match) return { code: 'io', detail: text };
  return { code: match[1], detail: match[2] };
}

function _eoFill(key, values) {
  return _t(key).replace(/\{(lang|detail)\}/g, function(_, name) { return values[name] || ''; });
}

// Over an installed language the backend asks "Replace?" itself, with a
// native dialog; the bridge only sends the words, in the user's language.
// "{lang}" stays in the text: the backend fills in the folder it chose.
function _eoReplaceQuestion(title) {
  return {
    title: title,
    text: _t('languageExists'),
    replace: _t('languageReplace'),
    cancel: _t('languageKeep')
  };
}

async function _eoAddLanguage() {
  var dialog = window.__TAURI__.dialog;
  var title = _t('addLanguageTitle');
  var known = await _eoKnownLanguages();
  var lang;
  try {
    lang = await invoke('import_dictionary', { known: known, question: _eoReplaceQuestion(title) });
  } catch (e) {
    var error = _eoImportError(e);
    window._eoLog('[SPELL] import failed: ' + error.code + ': ' + error.detail);
    var key = _EO_IMPORT_MESSAGES[error.code] || 'languageFailed';
    await dialog.message(_eoFill(key, { detail: error.detail }), { title: title, kind: 'error' });
    return null;
  }
  if (!lang) return null;
  window._eoLog('[SPELL] dictionary installed: ' + lang);
  // A running worker keeps the language list it started with, so a language
  // added after the first document needs a restart. The app does not restart
  // by itself: another window may hold unsaved changes.
  var running = SpellCheckBridge.reloadUserFolders();
  var added = running ? 'languageAddedRestart' : 'languageAdded';
  await dialog.message(_eoFill(added, { lang: lang }), { title: title, kind: 'info' });
  return lang;
}
window._eoAddLanguage = _eoAddLanguage;

// ── Start screen settings panel ──
// The gear in the top right corner opens a small panel with the interface
// language, "Add spell check language…", the recent files switch and the
// folders the file dialogs start in.

function _eoSettingsParts() {
  var toggle = document.getElementById('settings-toggle');
  var panel = document.getElementById('settings-panel');
  if (!toggle || !panel) return null;
  return { toggle: toggle, panel: panel };
}

function _eoSettingsIsOpen() {
  var parts = _eoSettingsParts();
  return !!parts && !parts.panel.hidden;
}

function _eoOpenSettings() {
  var parts = _eoSettingsParts();
  if (!parts) return;
  parts.panel.hidden = false;
  parts.toggle.setAttribute('aria-expanded', 'true');
  var first = parts.panel.querySelector('select, button, input');
  if (first) first.focus();
}

// returnFocus: false when the start screen is going away (a document opens).
function _eoCloseSettings(returnFocus) {
  var parts = _eoSettingsParts();
  if (!parts || parts.panel.hidden) return;
  parts.panel.hidden = true;
  parts.toggle.setAttribute('aria-expanded', 'false');
  if (returnFocus) parts.toggle.focus();
}

function _eoOnSettingsToggleClick() {
  if (_eoSettingsIsOpen()) {
    _eoCloseSettings(true);
    return;
  }
  _eoOpenSettings();
}

function _eoOnSettingsKeydown(event) {
  if (event.key !== 'Escape') return;
  if (!_eoSettingsIsOpen()) return;
  event.preventDefault();
  _eoCloseSettings(true);
}

function _eoOnSettingsOutsideClick(event) {
  var parts = _eoSettingsParts();
  if (!parts || parts.panel.hidden) return;
  if (parts.panel.contains(event.target)) return;
  if (parts.toggle.contains(event.target)) return;
  // Focus goes back to the gear only when the click left it nowhere useful:
  // a click on another button keeps the focus on that button.
  var focused = document.activeElement;
  var lost = !focused || focused === document.body || parts.panel.contains(focused);
  _eoCloseSettings(lost);
}

// The start screen's own light or dark look. Only the start screen uses it:
// the editors keep their own theme.
var EO_THEME_KEY = 'eo-start-theme';

function _eoStoredTheme() {
  try {
    return localStorage.getItem(EO_THEME_KEY) === 'light' ? 'light' : 'dark';
  } catch (e) {
    return 'dark';
  }
}

function _eoApplyTheme(theme) {
  var root = document.documentElement;
  if (root && root.dataset) root.dataset.theme = theme;
  document.querySelectorAll('[data-theme-choice]').forEach(function(button) {
    button.setAttribute('aria-pressed', String(button.dataset.themeChoice === theme));
  });
}

function _eoChooseTheme(theme) {
  try {
    localStorage.setItem(EO_THEME_KEY, theme);
  } catch (e) {
    if (window._eoLog) window._eoLog('[EO] Theme not stored: ' + (e.message || e));
  }
  _eoApplyTheme(theme);
}

// Display only. Desktop.js and the Linux bridge handle New. The editor
// frame handles Open, Save As and quick print. Save and clipboard actions
// use the SDK and the webview. Print preview is a separate command.
function _eoEditorShortcuts(type) {
  var mac = /Mac/.test(navigator.platform);
  var rows = [];
  function add(label, key, selector, shift) {
    rows.push({
      label: label,
      selector: selector,
      display: mac ? (shift ? '⇧⌘' : '⌘') + key : (shift ? 'Ctrl+Shift+' : 'Ctrl+') + key,
      aria: (mac ? 'Meta+' : 'Control+') + (shift ? 'Shift+' : '') + key
    });
  }
  if (type !== 'pdf') add('shortcutNew', 'N', '#fm-btn-create > a');
  add('openFile', 'O', '#fm-btn-local-open > a');
  add('shortcutSave', 'S', '#fm-btn-save > a');
  add('shortcutSaveAs', 'S', type === 'pdf' ? '#fm-btn-save-desktop > a' : '#fm-btn-download > a', true);
  add('shortcutPrint', 'P', '#fm-btn-print > a');
  add('shortcutCut', 'X', 'a.menu-item > .menu-item-icon.btn-cut');
  add('shortcutCopy', 'C', 'a.menu-item > .menu-item-icon.btn-copy');
  add('shortcutPaste', 'V', 'a.menu-item > .menu-item-icon.btn-paste');
  return rows;
}

function _eoInitShortcutReference() {
  var list = document.getElementById('editor-shortcuts');
  if (!list) return;
  list.replaceChildren();
  _eoEditorShortcuts('word').forEach(function(row) {
    var term = document.createElement('dt');
    term.dataset.i18n = row.label;
    term.textContent = _t(row.label);
    var keys = document.createElement('dd');
    var kbd = document.createElement('kbd');
    kbd.textContent = row.display;
    keys.appendChild(kbd);
    list.append(term, keys);
  });
}

function _eoInitThemeChoice() {
  _eoApplyTheme(_eoStoredTheme());
  document.querySelectorAll('[data-theme-choice]').forEach(function(button) {
    button.addEventListener('click', function() { _eoChooseTheme(button.dataset.themeChoice); });
  });
  var shortcut = document.getElementById('open-shortcut');
  if (shortcut && /Mac/.test(navigator.platform)) shortcut.textContent = '⌘ O';
}

// The folders the Open, Save As and New from template dialogs start in. The
// backend opens the folder dialog and keeps the choice (default_folders.rs):
// the webview only names which of the two folders, and shows the answer.
var EO_FOLDER_LABELS = { documents: 'documentsFolder', templates: 'templatesFolder' };
var _eoDefaultFolders = { documents: null, templates: null };

function _eoFolderParts(kind) {
  var path = document.getElementById(kind + '-folder-path');
  var choose = document.getElementById(kind + '-folder-choose');
  var reset = document.getElementById(kind + '-folder-reset');
  if (!path || !choose || !reset) return null;
  return { path: path, choose: choose, reset: reset };
}

// folders: what the backend answered, or nothing to repaint the last answer
// in another language.
function _eoRenderDefaultFolders(folders) {
  if (folders) _eoDefaultFolders = folders;
  Object.keys(EO_FOLDER_LABELS).forEach(function(kind) {
    var parts = _eoFolderParts(kind);
    if (!parts) return;
    var folder = _eoDefaultFolders[kind] || '';
    parts.path.textContent = folder || _t('folderNotSet');
    parts.path.title = folder;
    // Reset goes away with the folder: the focus it had moves to Choose.
    if (!folder && document.activeElement === parts.reset) parts.choose.focus();
    parts.reset.hidden = !folder;
  });
}

function _eoLogFolderError(e) {
  window._eoLog('[EO] Default folder not changed: ' + (e.message || e));
}

function _eoChooseDefaultFolder(kind) {
  return invoke('pick_default_folder', { kind: kind, title: _t(EO_FOLDER_LABELS[kind]) })
    .then(_eoRenderDefaultFolders)
    .catch(_eoLogFolderError);
}

function _eoResetDefaultFolder(kind) {
  return invoke('clear_default_folder', { kind: kind })
    .then(_eoRenderDefaultFolders)
    .catch(_eoLogFolderError);
}

function _eoInitDefaultFolders() {
  Object.keys(EO_FOLDER_LABELS).forEach(function(kind) {
    var parts = _eoFolderParts(kind);
    if (!parts) return;
    parts.choose.addEventListener('click', function() { _eoChooseDefaultFolder(kind); });
    parts.reset.addEventListener('click', function() { _eoResetDefaultFolder(kind); });
  });
  _eoRenderDefaultFolders();
  invoke('default_folders_state')
    .then(_eoRenderDefaultFolders)
    .catch(function(e) { window._eoLog('[EO] Default folders unavailable: ' + (e.message || e)); });
}

// options.onLanguageChange: runs after the UI language is stored.
// options.onRecentChange: runs after the recent files switch is stored.
function _eoInitStartSettings(options) {
  var parts = _eoSettingsParts();
  if (!parts) return;
  options = options || {};
  _eoInitThemeChoice();
  _eoInitShortcutReference();
  _eoInitDefaultFolders();

  parts.toggle.addEventListener('click', _eoOnSettingsToggleClick);
  document.addEventListener('keydown', _eoOnSettingsKeydown);
  document.addEventListener('click', _eoOnSettingsOutsideClick);

  document.getElementById('lang-select').addEventListener('change', function() {
    window._eoSetLang(this.value);
    _eoRenderDefaultFolders();
    if (options.onLanguageChange) options.onLanguageChange();
  });

  document.getElementById('add-language').addEventListener('click', function() {
    window._eoAddLanguage();
  });

  document.getElementById('recent-remember').addEventListener('change', function() {
    var done = options.onRecentChange || function() {};
    invoke('set_recent_files_enabled', { enabled: this.checked })
      .then(done)
      .catch(function(e) { window._eoLog('[EO] Recent files toggle failed: ' + (e.message || e)); });
  });

  _eoInitNewDocumentFormat();
  _eoInitDmabufSetting();
  _eoInitTitleBarSetting();
}
window._eoInitStartSettings = _eoInitStartSettings;

// The format new documents are created in: OOXML, the default, or ODF
// (new_document_format.rs). The next new document takes a change.
function _eoInitNewDocumentFormat() {
  var select = document.getElementById('new-format-select');
  if (!select) return;

  var saved = 'ooxml';
  invoke('new_document_format_state').then(function(format) {
    if (!format) return;
    saved = format;
    select.value = saved;
  }).catch(function(e) {
    window._eoLog('[EO] New document format not read: ' + (e.message || e));
  });

  select.addEventListener('change', function() {
    invoke('set_new_document_format', { format: select.value })
      .then(function(format) { saved = format; })
      .catch(function(e) {
        window._eoLog('[EO] New document format not stored: ' + (e.message || e));
        select.value = saved;
      });
  });
}
window._eoCloseSettings = _eoCloseSettings;

// Linux only: the hardware acceleration choice (automatic, on or off). The
// backend says whether this system has it and what is saved. A change applies
// after the app restarts; if the environment already sets the variable, that
// value wins and the note says so.
function _eoInitDmabufSetting() {
  var section = document.getElementById('dmabuf-section');
  var select = document.getElementById('dmabuf-select');
  var envNote = document.getElementById('dmabuf-env');
  if (!section || !select) return;

  var saved = 'auto';
  invoke('dmabuf_setting_state').then(function(state) {
    if (!state || !state.supported) return;
    saved = state.setting;
    select.value = saved;
    if (envNote) envNote.hidden = !state.envSet;
    section.hidden = false;
  }).catch(function(e) {
    window._eoLog('[EO] Hardware acceleration setting not read: ' + (e.message || e));
  });

  select.addEventListener('change', function() {
    invoke('set_dmabuf_setting', { setting: select.value })
      .then(function() { saved = select.value; })
      .catch(function(e) {
        window._eoLog('[EO] Hardware acceleration setting not stored: ' + (e.message || e));
        select.value = saved;
      });
  });
}

// Linux on Wayland only: who draws the window's title bar (the app, the
// system or nobody). The backend says whether this session has the setting,
// what is saved and which notes apply. A change applies after the app
// restarts; a title bar option or variable given at start wins, and the note
// says so.
function _eoInitTitleBarSetting() {
  var section = document.getElementById('title-bar-section');
  var select = document.getElementById('title-bar-select');
  var gnomeNote = document.getElementById('title-bar-gnome');
  var overrideNote = document.getElementById('title-bar-override');
  if (!section || !select) return;

  var saved = 'app';
  function show(state) {
    saved = state.setting;
    select.value = saved;
    if (gnomeNote) gnomeNote.hidden = !state.gnomeNote;
    if (overrideNote) overrideNote.hidden = !state.overridden;
  }

  invoke('title_bar_setting_state').then(function(state) {
    if (!state || !state.supported) return;
    show(state);
    section.hidden = false;
  }).catch(function(e) {
    window._eoLog('[EO] Title bar setting not read: ' + (e.message || e));
  });

  select.addEventListener('change', function() {
    invoke('set_title_bar_setting', { setting: select.value })
      .then(show)
      .catch(function(e) {
        window._eoLog('[EO] Title bar setting not stored: ' + (e.message || e));
        select.value = saved;
      });
  });
}

// The backend starts its error with this when it may not write the file: a
// read-only file or a folder the user cannot write to.
function _eoIsSaveLockedError(error) {
  var text = (error && error.message) || String(error);
  return text.indexOf('save-locked') === 0;
}

function _eoIsSaveDeniedError(error) {
  var text = (error && error.message) || String(error);
  return text.indexOf('save-denied') === 0;
}

// What the failed-save dialog says, from the backend's error.
function _eoSaveErrorText(error) {
  if (_eoIsFontCacheError(error)) return _t('pdfFontsErrorMsg');
  if (_eoIsOpenElsewhere(error)) return _t('saveElsewhereMsg');
  if (_eoIsSaveDeniedError(error)) return _t('saveDeniedMsg');
  if (_eoIsSaveLockedError(error)) return _t('saveLockedMsg');
  if (_eoErrorStartsWith(error, 'save-no-space')) return _t('saveNoSpaceMsg');
  if (_eoErrorStartsWith(error, 'save-missing-image')) return _t('saveMissingImageMsg');
  if (_eoErrorStartsWith(error, 'x2t-stopped')) return _t('saveConverterMsg');
  return _t('saveErrorMsg');
}

function _getEditor() {
  var ew = window.AscDesktopEditor._editorWindow || _findEditorWindow(window);
  if (ew) window.AscDesktopEditor._editorWindow = ew;
  var editor = ew && ew.Asc && ew.Asc.editor;
  return { ew: ew, editor: editor };
}

// Each document gets its own image address (docmedia/<instance>/<number>), so
// sdkjs treats an image pasted from another document as foreign and asks for
// it to be copied in, instead of resolving its bare name against this one.
function _eoSetDocumentUrls(ref) {
  var urls = ref.ew && ref.ew.AscCommon && ref.ew.AscCommon.g_oDocumentUrls;
  if (!urls) {
    window._eoLog('[EO] WARN: g_oDocumentUrls not available at load time');
    return;
  }
  var key = '';
  var failure = '';
  try {
    var xhr = new XMLHttpRequest();
    xhr.open('GET', ASC_PROTO_BASE + 'doc-key', false);
    xhr.send(null);
    if (xhr.status === 200) key = xhr.responseText;
    else failure = 'status ' + xhr.status;
  } catch(e) {
    failure = (e && e.message) || String(e);
  }
  if (key) {
    urls.documentUrl = ASC_PROTO_BASE + 'docmedia/' + key;
    window._eoLog('[EO] docmedia key=' + key);
  } else {
    // Images will not show; still better than an address shared with others.
    // console.error so the smoke tests count it on every platform.
    urls.documentUrl = ASC_PROTO_BASE + 'docmedia';
    console.error('[EO] doc-key unavailable (' + (failure || 'empty answer') +
      '): document images will not load');
  }
  var origGetImageUrl = urls.getImageUrl;
  urls.getImageUrl = function(strPath) {
    if (strPath && strPath.indexOf(ASC_PROTO_BASE) === 0)
      return strPath;
    return origGetImageUrl.call(this, strPath);
  };
}

// `options` carries what the file name alone cannot say: the display name of a
// document with no path yet, and the recovery payload for a document being
// replayed.
function _loadEditorBin(b64data, fileName, options) {
  var ref = _getEditor();
  if (!ref.editor) return;

  try {
    var binaryStr = atob(b64data);
    var bytes = new Uint8Array(binaryStr.length);
    for (var i = 0; i < binaryStr.length; i++) {
      bytes[i] = binaryStr.charCodeAt(i);
    }
    _eoOpenPhases.mark('doc_decoded');

    _eoSetDocumentUrls(ref);

    ClipboardHelper.installUrlPipelineOverrides(ref.ew.AscCommon);

    var editorDoc = ref.ew.document;
    var isLinux = navigator.platform && navigator.platform.indexOf('Linux') !== -1;

    var cellClipboard = ref.ew.AscCommonExcel && ref.ew.AscCommonExcel.g_clipboardExcel;
    if (cellClipboard && cellClipboard.drawSelectedArea && !cellClipboard.__eoTaintGuardInstalled) {
      var origDrawSelectedArea = cellClipboard.drawSelectedArea;
      cellClipboard.drawSelectedArea = function() {
        try {
          return origDrawSelectedArea.apply(this, arguments);
        } catch(e) {
          if (e.name === 'SecurityError') {
            window._eoLog('[EO] Copy: skipped image flavor (tainted canvas)');
            return null;
          }
          throw e;
        }
      };
      cellClipboard.__eoTaintGuardInstalled = true;
    } else if ((!cellClipboard || !cellClipboard.drawSelectedArea) && window.AscDesktopEditor._currentDocType === 'cell') {
      window._eoLog('[EO] WARN: drawSelectedArea taint guard NOT installed');
    }

    if (editorDoc) {
      if (_isMac) SlideshowEscGuard.install(editorDoc);

      if (isLinux) {
        // Must register before the Ctrl+V interceptor below: same document and
        // phase, so listener order is registration order, and the interceptor's
        // e.key === 'v' check needs the already-normalized key.
        KeyboardLayoutShim.install(editorDoc);

        // Once per editor: if WebKitGTK ever grants clipboard-write, sdkjs
        // copies through navigator.clipboard instead, which the paste guard
        // recognises by the HTML class only. The check deciding it is async.
        if (!window._eoNewCopyLogged) {
          window._eoNewCopyLogged = true;
          setTimeout(function() {
            try {
              var cb = ref.ew.AscCommon.g_clipboardBase;
              window._eoLog('[EO] clipboard: sdkjs isUseNewCopy=' +
                (cb && cb.isUseNewCopy ? cb.isUseNewCopy() : 'unavailable'));
            } catch(e) {}
          }, 3000);
        }

        editorDoc.addEventListener('keydown', function(e) {
          // WebKitGTK matches its native copy/cut/paste editing commands by
          // keyval, so with a non-Latin layout they never run (the clipboard
          // side of Issue #23). For normalized events, drive them from here:
          // execCommand for copy/cut (fires the same copy/cut DOM event the
          // native path uses), the bridge's Paste() for paste (execCommand
          // 'paste' is refused).
          if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.__eoLayoutNormalized) {
            if (e.key === 'c' || e.key === 'x') {
              var execOk = false;
              try {
                execOk = editorDoc.execCommand(e.key === 'c' ? 'copy' : 'cut');
              } catch(err) {
                window._eoLog('[EO] KeyShim ' + e.key + ': execCommand=error ' + (err.message || err));
              }
              // WebKitGTK refuses the cut command on sdkjs's collapsed DOM
              // selection; mirror sdkjs's own Button_Cut fallback: copy
              // natively, then delete the selection.
              if (e.key === 'x' && !execOk) {
                try { editorDoc.execCommand('copy'); } catch(err) {}
                var refCut = _getEditor();
                if (refCut.editor && refCut.editor.asc_SelectionCut) refCut.editor.asc_SelectionCut();
              }
              return;
            }
            if (e.key === 'v') {
              // Issue #24: let the paste listener below block the SDK's
              // duplicate insertion. With non-Latin layouts WebKitGTK normally
              // fires no paste event at all; the token then just expires.
              LinuxPasteGuard.beginKeystroke();
              // read_clipboard_text hangs ~30s when our own webview owns the
              // clipboard (it cannot answer the selection request while
              // waiting). In that case the last in-app copy IS
              // the clipboard content, so fall back to sdkjs's internal copy
              // buffer like Button_Paste does. A fast empty read means an
              // external owner without text: probe for an image as usual.
              var TIMED_OUT = { timedOut: true };
              var EDITOR_COPY = { editorCopy: true };
              _eoPasteEditorCopyFirst(_getEditor()).then(function(htmlResult) {
                if (htmlResult) {
                  window._eoLog('[EO] KeyShim v: result=' + htmlResult);
                  return EDITOR_COPY;
                }
                var timeoutP = new Promise(function(resolve) {
                  setTimeout(function() { resolve(TIMED_OUT); }, 1200);
                });
                return Promise.race([invoke('read_clipboard_text'), timeoutP]);
              }).then(function(text) {
                if (text === EDITOR_COPY) return;
                var refV = _getEditor();
                if (!refV.editor || !refV.ew || !refV.ew.AscCommon) return;
                var fmt = refV.ew.AscCommon.c_oAscClipboardDataFormat;
                if (text && text !== TIMED_OUT) {
                  refV.editor.asc_PasteData(fmt.Text, text);
                  window._eoLog('[EO] KeyShim v: result=text');
                  return;
                }
                if (text === TIMED_OUT) {
                  window._eoLog('[EO] KeyShim v: result=' +
                    (_eoPasteFromLastCopyBinary(refV) ? 'internal' : 'timeout-no-internal'));
                  return;
                }
                return ClipboardHelper.readNativeClipboardImage().then(function(imageFile) {
                  if (imageFile) {
                    refV.editor.AddImageUrl([imageFile]);
                    window._eoLog('[EO] KeyShim v: result=image');
                  } else {
                    window._eoLog('[EO] KeyShim v: result=empty');
                  }
                });
              }).catch(function(err) {
                window._eoLog('[EO] KeyShim v: error ' + (err && err.message || err));
              });
              return;
            }
          }
          if ((e.ctrlKey || e.metaKey) && e.key === 'v' && !e.shiftKey) {
            // Issue #24: the paste listener below blocks the SDK's duplicate
            // insertion of the same keystroke (it fires ~50ms later on the same
            // document), and tells this read whether sdkjs is pasting its own
            // copy, in which case no native image goes in.
            var keystroke = LinuxPasteGuard.beginKeystroke();
            // The image belongs to the document this key was pressed in; the
            // verdict can take up to the wait, and the editor may move on.
            var target = _getEditor();
            var targetDoc = _eoOpenDocumentUrl(target);
            ClipboardHelper.readNativeClipboardImage().then(function(imageFile) {
              if (!imageFile) {
                keystroke.settled.then(function(verdict) {
                  if (verdict !== 'internal') {
                    window._eoLog('[EO] Ctrl+V: no image reached the app (native read empty, paste event without image)');
                  }
                });
                return;
              }
              LinuxPasteGuard.afterNativeImage(keystroke, imageFile, function(file) {
                var now = _getEditor();
                if (!now.editor || now.editor !== target.editor || _eoOpenDocumentUrl(now) !== targetDoc) {
                  window._eoLog('[EO] Ctrl+V: native image dropped, the document changed while waiting');
                  return false;
                }
                now.editor.AddImageUrl([file]);
                return true;
              });
            });
          }
        }, true);
      }

      editorDoc.addEventListener('paste', function(e) {
        var cd = e.clipboardData;
        // Issue #24: on Linux, one Ctrl+V fires both the keydown interceptor
        // above (native clipboard read -> AddImageUrl) and the SDK's own
        // paste handler. A browser image copy carries no plain text, only a
        // text/html "<img src=...>" that the SDK would download and insert
        // as a second copy (through its hidden asc_pasteFrame iframe). While
        // the interceptor's read is in flight and the payload is image-shaped,
        // block the SDK handler: this capture listener runs before sdkjs's
        // bubble-phase ones, so stopPropagation is enough. Anything carrying
        // plain text (web text) or the editor's own copy must pass through.
        if (isLinux && LinuxPasteGuard.onPaste(cd)) {
          window._eoLog('[EO] paste: SDK paste suppressed (image payload, native read in flight)');
          e.preventDefault();
          e.stopPropagation();
          return;
        }
        if (!cd) return;
        var imagePath = ClipboardHelper.extractImageUriFromPaste(cd);
        if (imagePath) {
          e.preventDefault();
          e.stopPropagation();
          var ref = _getEditor();
          if (ref.editor) {
            // clipboardData is unreadable once this handler returns.
            _eoPasteUriImage(ref, imagePath, cd.getData('text/plain'));
          }
          return;
        }
        // On macOS, WKWebView exposes a Finder-copied file as a File object (not text/uri-list).
        // preventDefault stops the SDK from also inserting the icon as a duplicate data: URI.
        if (_isMac && cd.files && cd.files.length > 0) {
          var hasImageFile = false;
          for (var i = 0; i < cd.files.length; i++) {
            if (cd.files[i].type.indexOf('image/') === 0) {
              hasImageFile = true;
              break;
            }
          }
          if (hasImageFile) {
            e.preventDefault();
            e.stopPropagation();
            ClipboardHelper.readNativeClipboardImage().then(function(imageFile) {
              if (imageFile) {
                var ref = _getEditor();
                if (ref.editor) {
                  ref.editor.AddImageUrl([imageFile]);
                }
              }
            });
          }
        }
      }, true);
    }

    var opts = options || {};
    // Recovery queues its changes BEFORE the open so the editor applies them in
    // its pipeline. recovery_load already adopted the folder, so no session is
    // opened here.
    if (opts.recovery) {
      _recoveryEnqueue(ref, opts.recovery);
    }

    // A document with no file of its own is read like the file it came from.
    ref.editor.eoOdfSource = _eoIsOdfSheet(opts.sourceName || opts.name || _eoBaseName(fileName));

    // A PDF arrives as the file itself, not as an Editor.bin.
    var isPdf = window.AscDesktopEditor._currentDocType === 'pdf';
    var file = new ref.ew.AscCommon.OpenFileResult();
    file.data = bytes;
    file.bSerFormat = !isPdf;
    ref.editor.openDocument(file);
    _eoOpenPhases.mark('doc_parsed');
    ref.ew.AscCommon.History.UserSaveMode = true;
    if (!isPdf) _ensureCoreProps(ref);

    if (opts.recovery) {
      _recoveryMarkModified(opts.name || _eoBaseName(fileName));
    } else if (isPdf) {
      // No crash recovery for PDF yet: its changes cannot be replayed onto the file.
    } else if (!opts.skipRecovery) {
      _recoveryBegin(b64data, opts.name || _eoBaseName(fileName), opts.path || fileName || null, opts.sourceName);
    }

    if (fileName) {
      var name = fileName.replace(/\\/g, '/').split('/').pop();
      invoke('set_window_title', { name: name }).catch(function(){});
    }
  } catch(e) {
    window._eoLog('[EO] Error loading document:', e.message);
  }
}

// ── Spellcheck (issue #6) ───────────────────────────────────────────────────
//
// sdkjs ships a Hunspell engine compiled to WebAssembly
// (sdkjs/common/spell/spell/spell.js, loaded as a Web Worker) and our bundle has
// always carried it, unused: no dictionaries were packaged and no shell answered
// the editor. This wires both ends.
//
// The editor asks through AscDesktopEditor.SpellCheck(json) and expects the
// answer on asc_nativeOnSpellCheck inside its own frame. Both halves of that
// contract are installed by apiBase._coSpellCheckInit, which upstream only ever
// reaches from the co-authoring socket's auth reply (apiBase wires it to
// CoAuthoringApi.onSpellCheckInit). Offline there is no socket, so we call it
// ourselves from CreateEditorApi; it takes the AscDesktopEditor branch, installs
// asc_nativeOnSpellCheck and routes spellCheck/restart to us. It deliberately
// does NOT emit asc_onSpellCheckInit for a local file, which suits us: the list
// of languages upstream would send there is every language sdkjs knows, and we
// have two.
//
// The worker runs in the top window, not in the editor frame: it is created once
// and survives the iframe being torn down and rebuilt for the next document, so
// a dictionary is downloaded and parsed once per session.
//
// One rule the whole design hangs on, measured before it was written: asked
// about a language it has no dictionary for, the worker answers FALSE, not true
// (Dictionary.load marks a missing language "ready" with no data and Hunspell
// then fails every lookup). Letting it see an unpackaged language would
// underline every word of it. Unpackaged languages are therefore answered here,
// as correct, and never reach the worker.
var SpellCheckBridge = (function() {
  var WORKER_URL = 'sdkjs/common/spell/spell/spell.js';
  var MANIFEST_URL = 'dictionaries/manifest.json';
  var USER_DICT_KEY = 'eo-spell-userdict-v1';
  var USER_FOLDERS_COMMAND = 'list_user_dictionaries';
  // 0x0A, the primary language id shared by every Spanish locale.
  var SPANISH_PRIMARY_LANGUAGE = 10;

  var _worker = null;
  var _manifest = null;
  var _manifestPromise = null;
  var _packed = null;
  var _userWords = null;
  // Language folders found in the user's dictionaries directory. Null means the
  // answer has not arrived yet, which is not the same as an empty list.
  var _userFolders = null;
  var _userFoldersPromise = null;
  var _waitLogged = false;
  // performance.now() when the worker was created; 0 once its first answer
  // has been logged.
  var _workerStarted = 0;
  var _tasks = {};
  var _nextTaskId = 1;

  function _log(message) {
    window._eoLog('[SPELL] ' + message);
  }

  // The worker resolves dictionary URLs against this prefix, so it has to be
  // absolute. It points at the ascdesktop protocol rather than at the frontend
  // origin because that handler is the only place where the bundled
  // dictionaries and the user's folder can hide behind one base: the worker
  // asks for "<base>/<folder>/<folder>.aff" and never learns which of the two
  // answered. One base for every language also means one code path to keep
  // right, which is why the bundled ones moved over here too.
  //
  // ASC_PROTO_BASE already carries the per-platform spelling of that protocol
  // (a real custom scheme on mac and Linux, http://ascdesktop.localhost on
  // Windows, where WebView2 has no custom schemes), so it is reused rather than
  // spelled out again. Reaching it from inside the worker was verified on
  // WebKitGTK before this was written.
  function _dictionariesPath() {
    return ASC_PROTO_BASE + 'dictionaries';
  }

  // The Rust side answers with the folders that hold a usable pair of hunspell
  // files, the ones it refused and the ones that only carry hyphenation
  // patterns. All are logged: a folder that was ignored has to say so
  // somewhere, or a user who misnamed one is left with a language that
  // silently never appears.
  //
  // A failure here is not allowed to be fatal. An older binary without the
  // command, or any error at all, leaves the bridge with the bundled
  // dictionaries and a line in the log, which is exactly how v0.17.18 behaved.
  function _userFoldersReady() {
    if (_userFoldersPromise) return _userFoldersPromise;
    _userFoldersPromise = Promise.resolve().then(function() {
      return invoke(USER_FOLDERS_COMMAND);
    }).then(function(result) {
      var valid = (result && result.valid) || [];
      var skipped = (result && result.skipped) || [];
      var hyphenationOnly = (result && result.hyphenation_only) || [];
      _userFolders = valid.slice();
      if (valid.length) {
        _log('user dictionaries: ' + valid.join(', '));
      } else {
        _log('no user dictionaries installed');
      }
      if (hyphenationOnly.length) {
        _log('user dictionary folders used only for hyphenation: ' +
             hyphenationOnly.join(', '));
      }
      if (skipped.length) {
        _log('user dictionary folders ignored, each needs <folder>.aff and ' +
             '<folder>.dic named after the folder: ' + skipped.join(', '));
      }
    }).catch(function(e) {
      _userFolders = [];
      _log('the user dictionary folder could not be read, using the bundled ' +
           'dictionaries only: ' + (e.message || e));
    });
    return _userFoldersPromise;
  }

  // Both lists have to be in before the language map is worth caching.
  function _dictionariesReady() {
    return Promise.all([_manifestReady(), _userFoldersReady()]);
  }

  function _manifestReady() {
    if (_manifestPromise) return _manifestPromise;
    _manifestPromise = fetch(MANIFEST_URL).then(function(response) {
      if (!response.ok) throw new Error('HTTP ' + response.status);
      return response.json();
    }).then(function(list) {
      _manifest = Array.isArray(list) ? list : [];
      _log('manifest loaded: ' + _manifest.join(', '));
    }).catch(function(e) {
      _manifest = [];
      _log('manifest unavailable, spellcheck disabled: ' + (e.message || e));
    });
    return _manifestPromise;
  }

  // Every Spanish LCID web-apps knows about. The low 10 bits of an LCID are its
  // primary language, and 0x0A is Spanish, so the whole es-* family answers this
  // test without a table of our own to keep in step.
  //
  // The list comes from web-apps' own LanguageInfo rather than from the sdkjs
  // spellcheck table, which names only es-ES. It has to be enumerated, not
  // matched at call time: these LCIDs travel as keys in the worker's languages
  // map (the worker resolves languages[lcid] by exact key) and as the array
  // behind asc_onSpellCheckInit, which is what paints the dictionary icon on
  // each entry of the language picker.
  //
  // Entries without a third field are kept too, even though the picker hides
  // them: what the picker offers and what a document is tagged with are
  // different things, and es-ES_tradnl (1034) in particular is the Spanish LCID
  // that older Word documents carry. An LCID the picker does not know is simply
  // never looked up there, so the extra entries cost nothing.
  function _spanishVariants(editorWindow) {
    var found = [];
    try {
      var common = editorWindow && editorWindow.Common;
      var info = common && common.util && common.util.LanguageInfo;
      var table = (info && typeof info.getLanguages === 'function') ? info.getLanguages() : null;
      if (!table) return found;
      for (var code in table) {
        if (!table.hasOwnProperty(code)) continue;
        var lcid = parseInt(code, 10);
        if (!lcid || (lcid & 0x3FF) !== SPANISH_PRIMARY_LANGUAGE) continue;
        found.push(String(lcid));
      }
    } catch(e) {
      _log('the language table was unreadable, Spanish variants not aliased: ' + (e.message || e));
    }
    return found;
  }

  // LCID -> dictionary folder, for the packaged languages only. The LCID table
  // is sdkjs's own (AscCommon.spellcheckGetLanguages), never a copy of it: two
  // LCIDs may share one folder and that mapping is upstream's to maintain.
  function _packedLanguages(editorWindow) {
    if (_packed) return _packed;
    if (!_manifest) return null;
    // Null means the backend has not answered yet, which is not an empty list.
    // Computing the map now would cache a bundled-only answer for the whole
    // session, so the user's languages would never appear however long the
    // wait was. A failed command lands here as an empty array, not as null, so
    // that case still resolves to bundled-only instead of blocking.
    if (_userFolders === null) return null;
    var table = null;
    try {
      if (editorWindow && editorWindow.AscCommon &&
          typeof editorWindow.AscCommon.spellcheckGetLanguages === 'function') {
        table = editorWindow.AscCommon.spellcheckGetLanguages();
      }
    } catch(e) {}
    if (!table) return null;

    var map = {};
    var found = [];
    // The user's folders are matched to LCIDs through the same sdkjs table the
    // bundled ones use, by exact folder name. That is why the README asks for
    // the name the dictionaries repo gives the language: a folder this table
    // does not name has no LCID to be offered under, and the editor only ever
    // asks about languages by LCID.
    var userFolders = _userFolders;
    var matched = {};
    var shared = [];
    for (var lcid in table) {
      if (!table.hasOwnProperty(lcid)) continue;
      var folder = table[lcid] && table[lcid].name;
      if (!folder) continue;
      var bundled = _manifest.indexOf(folder) !== -1;
      var fromUser = userFolders.indexOf(folder) !== -1;
      if (fromUser) {
        if (!matched[folder]) {
          matched[folder] = true;
          if (bundled) shared.push(folder);
        }
      }
      if (!bundled && !fromUser) continue;
      map[String(lcid)] = folder;
      found.push(lcid + '=' + folder + (bundled ? '' : ' (user)'));
    }
    // Spanish is a single orthography. The RAE norm is shared across the
    // Spanish-speaking world and the rla-es dictionary bundled here is
    // pan-Hispanic, so every Spanish LCID is answered from the es_ES folder
    // instead of only es-ES itself: a document written in es-419 or es-MX was
    // getting no spellcheck at all, because the sdkjs table only names 3082.
    //
    // English deliberately does NOT get the same treatment. en_GB and en_AU
    // disagree with en_US on the spelling of ordinary words (colour/color,
    // realise/realize), so aliasing them to the en_US dictionary would underline
    // correct text, which is worse than checking nothing.
    //
    // Accepted cost: the worker keys its dictionaries by LCID, so a document
    // that really mixes several Spanish variants loads the same two files once
    // per variant in use. Rare, bounded, and not worth the complexity of a
    // shared-file cache inside a worker we do not own.
    if (_manifest.indexOf('es_ES') !== -1) {
      var variants = _spanishVariants(editorWindow);
      var aliased = 0;
      for (var i = 0; i < variants.length; i++) {
        if (map[variants[i]]) continue;
        map[variants[i]] = 'es_ES';
        aliased++;
      }
      if (aliased > 0) found.push(aliased + ' more Spanish variants=es_ES');
    }

    _packed = map;
    _log('packaged languages: ' + (found.length ? found.join(', ') : 'none'));
    if (shared.length) {
      _log('these languages ship with the app and were also found in the user ' +
           'folder, whose files are read first: ' + shared.join(', '));
    }
    var unmatched = [];
    for (var u = 0; u < userFolders.length; u++) {
      if (!matched[userFolders[u]]) unmatched.push(userFolders[u]);
    }
    if (unmatched.length) {
      _log('user dictionary folders this build has no language id for, the ' +
           'folder needs the name the dictionaries repo uses: ' + unmatched.join(', '));
    }
    return _packed;
  }

  function _loadUserDict() {
    if (_userWords) return _userWords;
    _userWords = {};
    try {
      var raw = localStorage.getItem(USER_DICT_KEY);
      if (raw) {
        var list = JSON.parse(raw);
        if (list && list.length) {
          for (var i = 0; i < list.length; i++) {
            if (typeof list[i] === 'string' && list[i]) _userWords[list[i]] = true;
          }
        }
      }
    } catch(e) {
      _log('user dictionary unreadable, starting empty: ' + (e.message || e));
    }
    return _userWords;
  }

  function _saveUserDict() {
    try {
      var list = [];
      for (var word in _userWords) {
        if (_userWords.hasOwnProperty(word)) list.push(word);
      }
      localStorage.setItem(USER_DICT_KEY, JSON.stringify(list));
    } catch(e) {
      _log('user dictionary not saved: ' + (e.message || e));
    }
  }

  function _isUserWord(userWords, word) {
    if (!userWords || !word) return false;
    var text = String(word);
    return !!(userWords[text] || userWords[text.toLowerCase()]);
  }

  // Pure. Splits one editor task into the part the worker may answer and the
  // part answered here, and keeps the index map that puts them back together.
  function _splitTask(data, packed, userWords) {
    var words = data.usrWords || [];
    var langs = data.usrLang || [];
    var length = Math.min(words.length, langs.length);
    var isSpell = data.type === 'spell';
    var hasPositions = !!(data.usrPos && data.usrPosEnd);

    var correct = new Array(length);
    var suggest = new Array(length);
    var map = [];
    var subWords = [], subLangs = [], subPos = [], subPosEnd = [];

    for (var i = 0; i < length; i++) {
      var packaged = !!(packed && packed[String(langs[i])]);
      if (!packaged || (isSpell && _isUserWord(userWords, words[i]))) {
        correct[i] = true;
        suggest[i] = [];
        continue;
      }
      map.push(i);
      subWords.push(words[i]);
      subLangs.push(langs[i]);
      if (hasPositions) {
        subPos.push(data.usrPos[i]);
        subPosEnd.push(data.usrPosEnd[i]);
      }
    }

    var workerData = null;
    if (map.length > 0) {
      workerData = {
        type: data.type,
        usrWords: subWords,
        usrLang: subLangs,
        ParagraphId: data.ParagraphId,
        RecalcId: data.RecalcId
      };
      if (hasPositions) {
        workerData.usrPos = subPos;
        workerData.usrPosEnd = subPosEnd;
      }
    }

    return { workerData: workerData, map: map, correct: correct, suggest: suggest };
  }

  // Pure. The answer is the ORIGINAL task object with only the result field
  // replaced, so every echoed field the editor put there survives untouched
  // whether or not this code knows what it is for.
  function _mergeAnswer(task, response) {
    var answer = {};
    for (var key in task.original) {
      if (task.original.hasOwnProperty(key)) answer[key] = task.original[key];
    }
    var i;
    if (task.original.type === 'suggest') {
      var suggest = task.suggest.slice();
      for (i = 0; i < task.map.length; i++) {
        suggest[task.map[i]] = (response && response.usrSuggest && response.usrSuggest[i]) || [];
      }
      answer.usrSuggest = suggest;
      delete answer.usrCorrect;
    } else {
      var correct = task.correct.slice();
      for (i = 0; i < task.map.length; i++) {
        correct[task.map[i]] = !!(response && response.usrCorrect && response.usrCorrect[i]);
      }
      answer.usrCorrect = correct;
    }
    return answer;
  }

  function _answer(payload) {
    var ref = _getEditor();
    if (!ref.ew || typeof ref.ew.asc_nativeOnSpellCheck !== 'function') {
      _log('answer dropped: editor frame not listening');
      return;
    }
    // Worker replies are asynchronous and can arrive after the document has
    // moved on (a reopen or replay rebuilt the paragraphs), where the editor's
    // callback dereferences a paragraph state that no longer exists. A stale
    // reply must never throw upward: drop it.
    try {
      ref.ew.asc_nativeOnSpellCheck(payload);
    } catch(e) {
      _log('[SPELL] stale spellcheck response dropped: ' + ((e && e.message) || e));
    }
  }

  // The first answer of a worker waits for its script, its wasm and the
  // dictionaries of the languages of that task.
  function _logFirstAnswer() {
    if (!_workerStarted) return;
    var waited = Math.round(performance.now() - _workerStarted);
    _workerStarted = 0;
    _log('first answer of the worker ' + waited + ' ms after it was created');
  }

  function _onWorkerMessage(data) {
    _logFirstAnswer();
    if (!data) return;
    var id = data.__eoTask;
    var task = (id !== undefined && id !== null) ? _tasks[id] : null;
    if (task) delete _tasks[id];
    if (!task) {
      _log('worker answer without a pending task, dropped');
      return;
    }
    _answer(_mergeAnswer(task, data));
  }

  function _ensureWorker(editorWindow) {
    if (_worker) return _worker;
    // The worker takes its language map once and ignores every later init, so
    // starting it before the user folders are known would lock those languages
    // out for the whole session. Waiting costs at most one request, which the
    // caller answers as correct rather than underlining anything, and the
    // editor asks again.
    if (!_userFolders) {
      if (!_waitLogged) {
        _waitLogged = true;
        _log('waiting for the user dictionary list before starting the worker');
      }
      return null;
    }
    var packed = _packedLanguages(editorWindow);
    if (!packed) return null;
    try {
      _worker = new Worker(WORKER_URL);
    } catch(e) {
      _log('worker could not be created: ' + (e.message || e));
      return null;
    }
    _workerStarted = performance.now();
    _worker.onerror = function(e) {
      _log('worker error: ' + ((e && e.message) || 'unknown') +
           ' at ' + ((e && e.filename) || '?') + ':' + ((e && e.lineno) || 0));
    };
    _worker.onmessage = function(event) {
      _onWorkerMessage(event.data);
    };
    _worker.postMessage({
      type: 'init',
      dictionaries_path: _dictionariesPath(),
      languages: packed
    });
    return _worker;
  }

  // apiBase.SpellCheckApi.restart sets isRestart and expects the "clear" echo to
  // clear it; every answer in flight until then is discarded by the editor. A
  // fresh worker is only built when the next task arrives.
  function _restart() {
    if (_worker) {
      try { _worker.terminate(); } catch(e) {}
      _worker = null;
    }
    _tasks = {};
    _answer('clear');
  }

  function _addWords(words) {
    if (!words || !words.length) return;
    var userWords = _loadUserDict();
    var changed = false;
    for (var i = 0; i < words.length; i++) {
      var word = String(words[i] || '');
      if (!word || userWords[word]) continue;
      userWords[word] = true;
      changed = true;
    }
    // The re-check is the editor's own move: asc_spellCheckAddToDictionary
    // calls _spellCheckRestart(word) right after this, so nothing to trigger.
    if (changed) _saveUserDict();
  }

  function _handleTask(data) {
    var ref = _getEditor();
    var packed = _packedLanguages(ref.ew) || {};
    var split = _splitTask(data, packed, _loadUserDict());
    var task = {
      original: data,
      map: split.map,
      correct: split.correct,
      suggest: split.suggest
    };

    if (!split.workerData) {
      _answer(_mergeAnswer(task, null));
      return;
    }

    var worker = _ensureWorker(ref.ew);
    if (!worker) {
      // Nothing to check against: answer everything as correct rather than
      // leaving the paragraph waiting forever for a reply.
      task.map = [];
      _answer(_mergeAnswer(task, null));
      return;
    }

    var id = _nextTaskId++;
    _tasks[id] = task;
    split.workerData.__eoTask = id;
    worker.postMessage(split.workerData);
  }

  function check(json) {
    try {
      if (json === 'clear') {
        _restart();
        return;
      }
      var data = (typeof json === 'string') ? JSON.parse(json) : json;
      if (!data) return;
      if (data.type === 'add') {
        _addWords(data.usrWords);
        return;
      }
      if (data.type !== 'spell' && data.type !== 'suggest') return;
      _handleTask(data);
    } catch(e) {
      _log('request failed: ' + (e.message || e));
    }
  }

  // A handler of web-apps is on the other side of this event, and what it does
  // with the list is not ours to guarantee. It must not be able to break the
  // chain it was called from: the spreadsheet's handler throws when the list
  // arrives before its side panel exists, and unguarded that surfaced as an
  // unhandled rejection and swallowed everything after the send.
  function _sendInit(api, lcids) {
    try {
      api.sendEvent('asc_onSpellCheckInit', lcids);
      _log('languages offered to the editor: ' + (lcids.length ? lcids.join(', ') : 'none'));
    } catch(e) {
      _log('the editor UI threw while taking the language list: ' + (e.message || e));
    }
  }

  // The spreadsheet builds its spellcheck side panel on the postload pass, well
  // after asc_onDocumentContentReady, and its own controller announces the new
  // panel with script:loaded:spellcheck immediately after creating it. That is
  // the first moment the list can be stored AND reach the panel's language
  // combo, so it is sent again there. Re-sending is idempotent (loadLanguages
  // rebuilds the whole list from the array), and the notification exists only in
  // the spreadsheet, so this is inert in the other two editors.
  function _watchSpellcheckPanel(api, editorWindow, lcids) {
    try {
      if (api.__eoSpellPanelWatched) return;
      var centre = editorWindow && editorWindow.Common && editorWindow.Common.NotificationCenter;
      if (!centre || typeof centre.on !== 'function') return;
      api.__eoSpellPanelWatched = true;
      centre.on('script:loaded:spellcheck', function() {
        if (api.__eoSpellPanelInit) return;
        api.__eoSpellPanelInit = true;
        _log('spellcheck panel built, sending the language list again');
        _sendInit(api, lcids);
      });
    } catch(e) {
      _log('could not watch for the spellcheck panel: ' + (e.message || e));
    }
  }

  function _emitInit(api, editorWindow) {
    _dictionariesReady().then(function() {
      // With both lists already in, this runs in the microtasks of the task
      // that sent asc_onDocumentContentReady, behind the ones the editor UI
      // queued first. The mark keeps their time out of spell_init.
      _eoOpenPhases.mark('microtasks');
      var packed = _packedLanguages(editorWindow) || {};
      var lcids = [];
      for (var lcid in packed) {
        // Strings, not numbers: web-apps compares these against the string keys
        // of its own language table (Main.js loadLanguages, _.indexOf).
        if (packed.hasOwnProperty(lcid)) lcids.push(String(lcid));
      }
      _watchSpellcheckPanel(api, editorWindow, lcids);
      _sendInit(api, lcids);
      _eoOpenPhases.mark('spell_init');
    });
  }

  function attach(api) {
    if (!api || api.__eoSpellWired) return;
    try {
      if (typeof api._coSpellCheckInit !== 'function') {
        _log('this build has no _coSpellCheckInit, spellcheck not wired');
        return;
      }
      api.__eoSpellWired = true;
      // A new API means a new editor frame: anything still in flight belongs to
      // the frame that is gone and would answer into a dead window.
      _tasks = {};
      var editorWindow = window.AscDesktopEditor._editorWindow;
      api._coSpellCheckInit();

      // Without this every language reports a dictionary (CSpellCheckApi
      // answers a flat true offline), so the editor would queue work for all of
      // them. The pre-marking in _splitTask stays as the belt to this braces.
      if (api.SpellCheckApi) {
        api.SpellCheckApi.checkDictionary = function(lang) {
          var packed = _packedLanguages(window.AscDesktopEditor._editorWindow || editorWindow);
          return !!(packed && packed[String(lang)]);
        };
      }

      // asc_onSpellCheckInit has no replay: sent before the UI registers its
      // handler it is simply lost, and sent after the document is ready it
      // arrives in time for the language pickers either way.
      api.asc_registerCallback('asc_onDocumentContentReady', function() {
        _emitInit(api, window.AscDesktopEditor._editorWindow || editorWindow);
      });
      _log('bridge attached to the editor API');
    } catch(e) {
      _log('attach failed: ' + (e.message || e));
    }
  }

  // Both lists are asked for as soon as the bridge loads, so they are in well
  // before the first document is ready and the worker never has to wait.
  _dictionariesReady();

  // Forgets the user folder list so the next document asks the backend again.
  // Returns true when the worker is already running with the old list.
  function reloadUserFolders() {
    _userFoldersPromise = null;
    _userFolders = null;
    _packed = null;
    _userFoldersReady();
    return _worker !== null;
  }

  return {
    check: check,
    attach: attach,
    reloadUserFolders: reloadUserFolders,
    // Hyphenation reads its dictionaries from the same base: one handler, one
    // whitelist, one 404 for whatever is missing.
    dictionariesPath: _dictionariesPath,
    // Exposed for the pure-function tests; not part of the editor contract.
    _splitTask: _splitTask,
    _mergeAnswer: _mergeAnswer
  };
})();

function _ensureCoreProps(ref) {
  try {
    var logicDoc = ref.editor.WordControl && ref.editor.WordControl.m_oLogicDocument;
    if (!logicDoc && ref.editor.wbModel) {
      logicDoc = ref.editor.wbModel;
    }
    if (logicDoc && !logicDoc.Core && ref.ew.AscCommon.CCore) {
      logicDoc.Core = new ref.ew.AscCommon.CCore();
    }
  } catch(e) {
    window._eoLog('[EO] _ensureCoreProps error: ' + (e.message || e));
  }
}

// macOS: sdkjs handles Esc in the slideshow without preventDefault, so the key
// also reaches AppKit, whose cancelOperation: toggles native fullscreen while
// the backend leaves it too; the two transitions cross and the window stays
// fullscreen. Preventing only the default keeps AppKit out: the event still
// reaches sdkjs, which ends the slideshow or drops the pen.
var SlideshowEscGuard = (function() {
  var active = false;

  function onKeyDown(e) {
    if (!active) return;
    if (e.keyCode !== 27) return;
    e.preventDefault();
  }

  // Called on every editor load; the document flag keeps it to one listener.
  function install(doc) {
    if (!doc || doc.__eoSlideshowEscGuardInstalled) return;
    doc.addEventListener('keydown', onKeyDown, true);
    doc.__eoSlideshowEscGuardInstalled = true;
  }

  // A system exit (green button, Ctrl+Cmd+F) leaves it on until the slideshow
  // ends; Esc then only ends the slideshow, which turns it off.
  function setActive(on) {
    active = on;
  }

  return { install: install, setActive: setActive };
})();

// The window has no fullscreen permission in the webview; the backend command
// sets it and restores the earlier maximized state on exit.
function _eoSetPresentationFullscreen(on) {
  SlideshowEscGuard.setActive(on);
  invoke('set_presentation_fullscreen', { on: on }).catch(function(e) {
    _eoLog('[presentation] fullscreen ' + on + ' failed:', e);
  });
}

window.AscDesktopEditor = {
  IsLocalFile: () => true,
  GetEditorId: () => 'euro-office-lite',
  CheckNeedWheel: function() { return true; },

  getFontsSprite: function(suffix) {
    suffix = suffix || '';
    return '../../../../sdkjs/common/Images/fonts_thumbnail' + suffix + '.png';
  },
  isSupportBinaryFontsSprite: false,

  // sdkjs loads hyphenation dictionaries from "<this>" + "de_CH/hyph_de_CH.dic",
  // so the base ends in a slash. Without this it asks the frontend origin,
  // whose single page fallback answers a missing file with index.html and 200;
  // sdkjs then marks the language loaded and hyphenates with no dictionary.
  // The ascdesktop handler answers a missing dictionary with 404 instead.
  getDictionariesPath: function getDictionariesPath() {
    return SpellCheckBridge.dictionariesPath() + '/';
  },

  _editorWindow: null,
  _currentDocType: null,
  _isModified: false,
  _isPrinting: false,

  CreateEditorApi: function(api) {
    try {
      var frames = document.querySelectorAll('iframe');
      for (var i = 0; i < frames.length; i++) {
        try {
          if (frames[i].contentWindow && frames[i].contentWindow.Asc) {
            window.AscDesktopEditor._editorWindow = frames[i].contentWindow;
            break;
          }
        } catch(e) {}
      }
    } catch(e) {}

    if (!window.AscDesktopEditor._editorWindow) {
      window.AscDesktopEditor._editorWindow = _findEditorWindow(window);
    }

    _eoWatchOpenPhases(api);
    _eoWatchEditingError(api);
    _eoWatchCellEdit(api);
    SpellCheckBridge.attach(api);
  },

  LocalStartOpen: function() {
    _eoOpenPhases.mark('doc_request');
    var ref = _getEditor();
    if (!ref.editor) return;

    var doOpen = function() {
      try {
        if (window._pendingFileData) {
          var pending = window._pendingFileData;
          window._pendingFileData = null;
          _loadEditorBin(pending.data, pending.path, {
            name: pending.name,
            path: pending.path,
            sourceName: pending.sourceName || null,
            skipRecovery: !!pending.recovery,
            recovery: pending.recovery || null
          });
        } else if (_eoAwaited) {
          // The editor of a file: a blank document must not take its place.
          window._eoLog('[EO] LocalStartOpen: no document left for this editor');
        } else {
          _eoSetDocumentUrls(ref);
          var emptyData = ref.ew.AscCommon.getEmpty();
          var file = new ref.ew.AscCommon.OpenFileResult();
          file.data = emptyData;
          file.bSerFormat = true;
          ref.editor.openDocument(file);
          ref.ew.AscCommon.History.UserSaveMode = true;
          _ensureCoreProps(ref);
          // A document that never existed on disk still holds work worth
          // recovering, and these are the bytes its changes apply to.
          _recoveryBegin(_eoBytesToB64(emptyData), _t('newDocument'), null);
        }
      } catch(e) {
        window._eoLog('[EO] LocalStartOpen error:', e.message);
      }
    };

    var awaited = _eoAwaited;
    // The open failed: this editor is being removed and opens nothing.
    if (awaited && awaited.state === 'failed') return;
    if (awaited && awaited.state === 'converting') {
      window._eoLog('[EO] LocalStartOpen: the document is still being converted');
      awaited.arrival.then(function() { setTimeout(doOpen, 100); });
      return;
    }
    setTimeout(doOpen, 100);
  },

  CheckUserId: () => 'local-user',

  // The dialog opens in the backend, which keeps the paths. The editor gets
  // _eoEditorFileName(file) for each file, which only the bridge understands,
  // except for the dialogs whose path goes into the document as text.
  OpenFilenameDialog: function(filterType, allowMultiple, callback) {
    invoke('pick_files', { kind: filterType, multiple: !!allowMultiple }).then(function(files) {
      if (!files || !files.length) return;
      var names = files.map(_eoEditorFileName);
      if (callback) callback(allowMultiple ? names : names[0]);
    }).catch(function(e) {
      window._eoLog('[EO] OpenFilenameDialog error: ' + (e.message || e));
    });
  },

  // `file` is { token, name } from the backend; without it, the open dialog.
  LocalFileOpen: async function(file) {
    // One open at a time: Ctrl+O stays live while the indicator is up.
    if (!file && _eoIsOpening()) return;
    if (!file) file = await _eoPickDocument();
    if (!file || !file.token) return;
    // Another open may have started meanwhile, during the dialog (a file the
    // Finder hands over): this one waits, then goes where it would have gone.
    // Two at once in one window can leave the backend and the editor with
    // different files. No await between this check and the open below: each
    // open sets the indicator (or the Markdown mark) before its own first
    // await, so the next waiter woken with this one sees it and waits again.
    while (_eoIsOpening()) {
      window._eoLog('[OPEN] waiting for the open in progress: ' + file.name);
      await _eoOpeningEnded();
    }

    // The open document stays as it is, saved or not.
    if (!_eoOpensHere()) {
      await _eoOpenInNewWindow(file);
      return;
    }

    if (file.newDocument) {
      await _eoCreateFromTemplate(file);
      return;
    }

    // No editor mounted yet: open it the way the start screen's Open file
    // button does. _loadEditorBin needs a mounted editor, so it cannot help here.
    if (window._eoOpenPath) {
      await window._eoOpenPath(file);
      return;
    }
    window._eoLog('[EO] LocalFileOpen: editor launcher unavailable, cannot open ' + file.name);
  },

  LocalFileSave: function(param, password, docinfo, fileType, jsonOptions) {
    // Capture the SDK request now. Reserve a place before any await. Earlier
    // saves own Editor.bin until their conversion (or picker) finishes.
    var asCopy = _eoExportRequested;
    var revision = _eoRevision();
    var wasModified = _eoUnsavedChanges;
    var destination = _eoDestination;
    var previous = _eoLastWrite;
    var begun = _eoBeginSave(true);
    var print = _eoWaitForPrint();
    _eoSaveSerial++;
    if (!previous || !_eoSameEditor(previous.revision)) {
      var index = revision.editor && revision.editor.LastUserSavedIndex;
      // The host's direct saveas command does not call asc_Save first.
      if (index === undefined && revision.history) index = revision.history.UserSavedIndex;
      revision.savedPoint = { confirmed: _eoHistoryPoint(revision.history, index) };
    } else {
      // sdkjs only has one LastUserSavedIndex. Keep the last confirmed
      // point across the queue, including when the first write fails.
      revision.savedPoint = previous.revision.savedPoint;
    }
    var write = (async function() {
      var saved = false;
      try {
        await print;
        if (previous) await previous.done.catch(function(){});
        if (!_eoSameEditor(revision)) return false;
        // A preceding write may have saved the very revision this export
        // or cancelled picker is supposed to preserve.
        if (previous && revision.savedPoint === previous.revision.savedPoint) {
          wasModified = _eoUnsavedChanges;
        }
        // Do not serialize edits made while waiting or redirect a pending
        // Ctrl+S to a file a preceding Save As has just made current.
        var explicitTarget = asCopy || (param && param.indexOf('saveas=true') !== -1);
        if (!_eoSameRevision(revision) || (!explicitTarget && destination !== _eoDestination)) {
          _eoEndSaveKeepingModified(revision, wasModified);
          return false;
        }
        saved = await window.AscDesktopEditor._saveDocument(
          param, password, docinfo, fileType, jsonOptions, asCopy, revision, wasModified);
        return saved === true;
      } finally {
        if (!saved && _eoSameEditor(revision)) _eoRestoreModified(wasModified);
        await _eoEndSave(begun);
        _eoWrites.delete(write);
        if (_eoLastWrite.done === write) _eoLastWrite = null;
      }
    })();
    _eoLastWrite = { revision: revision, done: write };
    _eoWrites.add(write);
    return write;
  },

  // `asCopy`: an Export, which writes a copy and leaves the window on its
  // document whatever the format.
  _saveDocument: async function(param, password, docinfo, fileType, jsonOptions, asCopy, ref, wasModified) {
    var isSaveAs = asCopy || (param && param.indexOf('saveas=true') !== -1);

    var docType = window.AscDesktopEditor._currentDocType || 'word';
    window._eoLog('[SAVE] docType=' + docType + ' saveAs=' + !!isSaveAs + ' fileType=' + fileType);

    if (!ref.editor) {
      window._eoLog('[EO] LocalFileSave aborted: editor API not found');
      return;
    }

    if (docType === 'pdf') {
      // The offline PDF editor offers Save As. Its save_pdf command always
      // adopts the target. Never turn a download/export into that operation.
      if (asCopy) return _eoFailSave(ref, 'unsupported PDF export', wasModified);
      return _eoSavePdf(ref, isSaveAs, wasModified);
    }

    try {
      var binData = ref.editor.asc_nativeGetFile();
      if (!binData) {
        window._eoLog('[EO] LocalFileSave aborted: asc_nativeGetFile returned no data');
        _eoEndSaveKeepingModified(ref, wasModified);
        return;
      }

      var b64;
      if (typeof binData === 'string') {
        b64 = btoa(binData);
      } else {
        var binary = '';
        var bytes = new Uint8Array(binData);
        for (var i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]);
        b64 = btoa(binary);
      }

      // The backend could not take the document, for example with the disk
      // of its temp folder full: nothing was saved, and the dialog says so.
      try {
        _eoRequireSaveAck(await invoke('write_editor_bin', { data: b64 }));
      } catch(writeErr) {
        window._eoLog('[EO] Save failed: Editor.bin not written: ' + writeErr);
        await _eoFailSave(ref, writeErr, wasModified);
        return;
      }

      var current = await invoke('current_document');
      if (!_eoSameEditor(ref)) return;
      var currentName = current ? current.name : null;
      if (!isSaveAs && !current) isSaveAs = true;
      var proposedExt = null;
      if (!isSaveAs && !_eoSavesInPlace(currentName)) {
        isSaveAs = true;
        proposedExt = _eoProposedFormat(docType, currentName);
      }
      // A cancelled Save As, an Export or a PDF leaves the open document where
      // it was, so it must not end as a save.
      var keepsDocument = false;

      if (isSaveAs) {
        // Ctrl+S on a .doc arrives with the .doc format (66), which x2t 10
        // does not write: the proposed format wins over the document's own.
        var requestedExt = proposedExt || _EO_FORMAT_EXTENSIONS[fileType] || null;
        // A document with no file yet offers the format it was created in.
        var offeredName = currentName || await _eoNewDocumentFileName();

        // The backend opens the dialog: where it starts after a recovery and
        // the extension the chosen name gets are decided there.
        var filters = _eoSaveAsFilters(docType, requestedExt, offeredName, _isLinux, _isMac);
        var pickArgs = { filters: filters, requestedExt: requestedExt };
        window._eoLog('[SAVE] dialog filters=' + filters.map(function(filter) { return filter.extensions[0]; }).join(','));
        var suggestedName = current ? null : _eoSuggestedSaveName(filters);
        if (suggestedName) pickArgs.suggestedName = suggestedName;
        var target = await invoke('pick_save_target', pickArgs);
        if (!_eoSameEditor(ref)) return;
        keepsDocument = !target;
        if (target) {
          var pathExt = target.name.split('.').pop().toLowerCase();
          try {
            // The window stays on its document after an Export, and never
            // edits a PDF it wrote.
            var saveArgs = { token: target.token, copy: !!asCopy || pathExt === 'pdf' };
            if (pathExt === 'pdf') {
              saveArgs = _eoWithSheetLocale(ref, saveArgs);
              saveArgs = _eoWithSheetsOfExport(saveArgs, jsonOptions);
            }
            var answer = await invoke('save_file_as', saveArgs);
            keepsDocument = saveArgs.copy || answer === _EO_SAVED_COPY;
            if (!keepsDocument) {
              _eoRequireSaveAck(answer);
              if (!_eoSameEditor(ref)) return;
              _eoDestination++;
              _eoShowSavedName(target.name);
            }
          } catch(saveErr) {
            window._eoLog('[EO] SaveAs failed: ' + saveErr);
            await _eoFailSave(ref, saveErr, wasModified);
            return;
          }
        }
      } else {
        try {
          _eoRequireSaveAck(await invoke('save_file', { data: '' }));
        } catch(saveErr) {
          // Same dialog the Save As path shows. A save can fail for reasons the
          // user is the only one who can act on, a read-only location or a full
          // disk, and the editor's own "saved" indicator says nothing about it:
          // without this the document looks written and is not.
          window._eoLog('[EO] Save failed: ' + saveErr);
          await _eoFailSave(ref, saveErr, wasModified);
          return;
        }
      }

      if (keepsDocument) {
        _eoEndSaveKeepingModified(ref, wasModified);
        return;
      }
      return _eoWritten(ref, true);
    } catch(e) {
      window._eoLog('[EO] Error saving file:', e);
      _eoEndSaveKeepingModified(ref, wasModified);
    }
  },

  LocalFileCreate: async (type) => {
    return await invoke('create_new', { docType: type, language: _eoBlankLanguage(type) });
  },

  DownloadFiles: function(urls, otherParams, callback) {
    if (!urls || !urls.length) {
      if (callback) callback({});
      return;
    }
    var fileMap = {};
    var pending = urls.length;
    urls.forEach(function(url) {
      try {
        var xhr = new XMLHttpRequest();
        xhr.open('GET', ASC_PROTO_BASE + 'download-to-media/' + encodeURIComponent(url), false);
        xhr.send(null);
        if (xhr.status === 200 && xhr.responseText) {
          fileMap[url] = xhr.responseText;
        } else {
          window._eoLog('[EO] DownloadFiles failed for ' + url + ': status ' + xhr.status);
        }
      } catch(e) {
        window._eoLog('[EO] DownloadFiles error for ' + url + ': ' + (e.message || e));
      }
      pending--;
      if (pending === 0 && callback) callback(fileMap);
    });
  },

  convertFile: function(filePath, targetFormat, callback) {
    _eoConvertForInsert(filePath).then(function(result) {
      if (!result) {
        if (callback) callback(null);
        return;
      }
      var binB64 = result.data;
      var raw = atob(binB64);
      var bytes = new Uint8Array(raw.length);
      for (var i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);

      var fileObj = {
        _data: bytes,
        _images: result.images || {},
        get: function() { return this._data; },
        getImages: function() { return this._images; },
        close: function() { this._data = null; this._images = null; }
      };
      if (callback) callback(fileObj);
    }).catch(function(e) {
      window._eoLog('[EO] convertFile error: ' + (e.message || e));
      if (callback) callback(null);
    });
  },

  CompareDocumentFile: function(file, oOptions) {
    _eoInsertInto(file, 'onDocumentCompare', oOptions, 'CompareDocumentFile');
  },

  CompareDocumentUrl: function(file, oOptions) {
    _eoInsertInto(file, 'onDocumentCompare', oOptions, 'CompareDocumentUrl');
  },

  MergeDocumentFile: function(file, oOptions) {
    _eoInsertInto(file, 'onDocumentMerge', oOptions, 'MergeDocumentFile');
  },

  MergeDocumentUrl: function(file, oOptions) {
    _eoInsertInto(file, 'onDocumentMerge', oOptions, 'MergeDocumentUrl');
  },

  LocalFileGetSourcePath: () => '',
  // An open PDF is always a file on disk. The PDF editor sets its modified mark
  // from History.Have_Changes(), which counts a file never saved as modified;
  // the other editors skip that check, and the spreadsheet one also reads this
  // for link paths, so they keep false.
  LocalFileGetSaved: () => window.AscDesktopEditor._currentDocType === 'pdf',
  LocalFileGetImageUrl: function(url) {
    if (!url) return url;
    if (url.indexOf('data:') === 0 || url.indexOf('blob:') === 0) return url;
    // An image of another document, or of an earlier one in this window:
    // copied into this document's media/ under a name that clashes with none.
    if (url.indexOf(ASC_PROTO_BASE + 'docmedia/') === 0) {
      try {
        var importXhr = new XMLHttpRequest();
        importXhr.open('GET', ASC_PROTO_BASE + 'import-media/' + encodeURIComponent(url), false);
        importXhr.send(null);
        if (importXhr.status === 200 && importXhr.responseText) return importXhr.responseText;
      } catch(e) {
        window._eoLog('[EO] paste: image import error: ' + (e.message || e));
      }
      window._eoLog('[EO] paste: image source gone ' + _eoLimitLogText(url, 160));
      // A name nothing will ever stage: the image stays missing, never shows
      // one of this document's own.
      return 'eo-missing-' + Date.now() + '-' + (url.split('/').pop() || 'image');
    }
    if (url.indexOf(ASC_PROTO_BASE) === 0) return url;
    // Already in media/: copy-to-media would look in insert_tmp/media/ and fail.
    if (ClipboardHelper.isStagedImage(url)) return url;
    // Granted images and pasted paths are both copied by the backend.
    var protocol = (url.indexOf('http://') === 0 || url.indexOf('https://') === 0)
      ? 'download-to-media' : 'copy-to-media';
    try {
      var xhr = new XMLHttpRequest();
      xhr.open('GET', ASC_PROTO_BASE + protocol + '/' + encodeURIComponent(url), false);
      xhr.send(null);
      if (xhr.status !== 200) {
        window._eoLog('[EO] LocalFileGetImageUrl ' + protocol + ' failed: status ' + xhr.status +
          ' url=' + _eoLimitLogText(url, 160));
      }
      if (xhr.status === 200 && xhr.responseText) {
          var result = xhr.responseText;
          if (protocol === 'download-to-media') {
            result = result.replace(/\\/g, '/').split('/').pop();
          }
          return result;
      }
    } catch(e) {
      window._eoLog('[EO] LocalFileGetImageUrl error: ' + (e.message || e));
    }
    return url;
  },
  LocalFileGetModified: function() { return window.AscDesktopEditor._isModified; },
  LocalFileSetModified: _eoSetModified,

  GetOpenedFile: function(data) { return null; },

  Copy: function() {
    var ref = _getEditor();
    if (!ref.ew) { window._eoLog('[EO] WARN: Copy - editor context not available'); return; }
    var cb = ref.ew.AscCommon && ref.ew.AscCommon.g_clipboardBase;
    if (cb) {
      if (cb.inputContext && cb.inputContext.HtmlArea) cb.inputContext.HtmlArea.focus();
      if (cb.CommonDiv_Execute_CopyCut) cb.CommonDiv_Execute_CopyCut();
    }
    try {
      ref.ew.document.execCommand('copy');
    } catch(e) {
      window._eoLog('[EO] Copy: execCommand=error ' + (e.message || e));
    }
  },
  Paste: async () => {
    var platform = _isWindows ? 'win' : _isMac ? 'mac' : 'linux';
    var order = _isMac ? 'image-first' : 'text-first';
    window._eoLog('[CLIPBOARD] paste platform=' + platform + ' order=' + order);
    var editorCopy = await _eoPasteEditorCopyFirst(_getEditor());
    if (editorCopy) {
      window._eoLog('[CLIPBOARD] paste result=' + editorCopy);
      return;
    }
    var imageFile = null;
    var text = null;
    var probeImage = async function() {
      try {
        imageFile = await ClipboardHelper.readNativeClipboardImage();
      } catch(e) {
        window._eoLog('[EO] Paste: image probe -> error ' + (e.message || e));
      }
    };
    var textTimedOut = false;
    var probeText = async function() {
      try {
        // read_clipboard_text hangs ~30s when our own webview owns the X11
        // selection - exactly the copy-then-paste-in-app flow.
        // Race it and fall back to the SDK's internal copy buffer on timeout;
        // the image probe is skipped too, it hangs the same way.
        var TIMED_OUT = { timedOut: true };
        var result = await Promise.race([
          invoke('read_clipboard_text'),
          new Promise(function(resolve) { setTimeout(function() { resolve(TIMED_OUT); }, 1200); })
        ]);
        if (result === TIMED_OUT) textTimedOut = true;
        else text = result;
      } catch(e) {
        window._eoLog('[EO] Paste: text probe -> error ' + (e.message || e));
      }
    };
    if (_isMac) {
      await probeImage();
      if (!imageFile) await probeText();
    } else {
      await probeText();
      // A single-image-file copy from a file manager arrives with the file
      // PATH as the text flavor; prefer the image probe there (Issue #24
      // arc, L2: context menu pasted the path as text).
      if (!textTimedOut && (!text || ClipboardHelper.looksLikeImageFilePath(text))) await probeImage();
    }
    if (textTimedOut) {
      try {
        if (_eoPasteFromLastCopyBinary(_getEditor())) {
          window._eoLog('[CLIPBOARD] paste result=internal');
        } else {
          window._eoLog('[CLIPBOARD] paste result=timeout-no-internal');
        }
      } catch(e) {
        window._eoLog('[EO] Paste: branch=internal -> error ' + (e.message || e));
      }
      return;
    }
    if (imageFile && (!text || _isMac || ClipboardHelper.looksLikeImageFilePath(text))) {
      try {
        var ref = _getEditor();
        if (ref.editor) {
          ref.editor.AddImageUrl([imageFile]);
          window._eoLog('[CLIPBOARD] paste result=image');
        }
      } catch(e) {
        window._eoLog('[EO] Paste: branch=image -> error ' + (e.message || e));
      }
      return;
    }
    if (text) {
      try {
        var ref = _getEditor();
        if (ref.editor && ref.ew && ref.ew.AscCommon) {
          ref.editor.asc_PasteData(ref.ew.AscCommon.c_oAscClipboardDataFormat.Text, text);
          window._eoLog('[CLIPBOARD] paste result=text');
        }
      } catch(e) {
        window._eoLog('[EO] Paste: branch=text -> error ' + (e.message || e));
      }
      return;
    }
    window._eoLog('[CLIPBOARD] paste result=empty');
  },
  Cut: function() {
    var ref = _getEditor();
    if (!ref.ew) { window._eoLog('[EO] WARN: Cut - editor context not available'); return; }
    var cb = ref.ew.AscCommon && ref.ew.AscCommon.g_clipboardBase;
    if (cb) {
      if (cb.inputContext && cb.inputContext.HtmlArea) cb.inputContext.HtmlArea.focus();
      if (cb.CommonDiv_Execute_CopyCut) cb.CommonDiv_Execute_CopyCut();
    }
    var execOk = false;
    try {
      execOk = ref.ew.document.execCommand('cut');
    } catch(e) {
      window._eoLog('[EO] Cut: execCommand=error ' + (e.message || e));
    }
    // WebKit can refuse the cut command on sdkjs's collapsed DOM selection
    // mirror sdkjs's own Button_Cut fallback: copy natively,
    // then delete the selection.
    if (!execOk) {
      try { ref.ew.document.execCommand('copy'); } catch(e) {}
      if (ref.editor && ref.editor.asc_SelectionCut) ref.editor.asc_SelectionCut();
    }
  },

  _pendingPrinter: null,

  Print: async function(optionsJson) {
    var printerName = window.AscDesktopEditor._pendingPrinter;
    var systemDialog = false;
    var quick = false;
    var panel = false;
    var copies;
    var pages;
    if (optionsJson) {
      try {
        var parsed = JSON.parse(optionsJson);
        if (parsed.nativeOptions) {
          // The system link also carries the printer selected in the panel.
          systemDialog = _isWindows && parsed.nativeOptions.usesystemdialog === true;
          quick = parsed.nativeOptions.quickPrint === true;
          panel = _isWindows && !quick && !systemDialog;
          // An incomplete panel request must not inherit an earlier destination.
          if (panel || parsed.nativeOptions.printer) printerName = parsed.nativeOptions.printer;
          if (panel) {
            copies = parsed.nativeOptions.copies;
            pages = parsed.nativeOptions.pages;
          }
        }
      } catch(e) {}
    }

    var ref = _getEditor();
    if (!ref.editor) return;
    // Later panel selections apply to the next job, even if lookup is slow.
    var chosenAtStart = _isWindows && quick && ref.ew._eoChosenPrinter;
    var picked = _eoTakePrintPanelChoice(ref);
    if (_eoPrintRunning) {
      await _eoRefusePrint();
      return;
    }

    // Counted with the saves while it runs. sdkjs reports nothing as saved
    // for a print: asc_Print calls this without going through asc_Save.
    var begun = _eoBeginSave();
    // Only wait for saves already ahead of this print. Later saves
    // wait for the shared input, never the other way around.
    var previous = _eoLastWrite;
    var quickWindows = _isWindows && quick && !systemDialog;
    var printRevision = (panel || quickWindows) && previous ? _eoRevision() : null;
    var print = _eoBeginPrint(_isWindows && !systemDialog && !!(panel || quick || printerName));
    var wasModified = _eoUnsavedChanges;
    // SumatraPDF ignores counts outside this range even though the panel
    // accepts larger numbers. Refuse them before writing the print PDF.
    var invalidCopies = copies !== undefined && (!Number.isInteger(copies) || copies < 1 || copies > 999);
    var sheet;
    var selectionError;
    if ((panel || systemDialog) && window.AscDesktopEditor._currentDocType === 'cell') {
      // Even a refused print must wait its turn before calling EndSave.
      try {
        sheet = _eoWindowsSheetChoice(picked, ref.editor);
      } catch(e) {
        selectionError = e || new Error('Invalid spreadsheet print settings');
      }
    }
    var failure = null;
    var snapshot;
    try {
      var pdf = window.AscDesktopEditor._currentDocType === 'pdf';
      var printArgs;
      var snapshotError;
      if (quickWindows) {
        // Freeze bytes and options before any wait. Edits may not reach History.
        // Only memory is private here. Even errors must wait for the prior save.
        try {
          if (ref.editor.__eoReviewViewNotLeft) throw new Error('Review view exit failed');
          snapshot = pdf ? _eoPdfChanges(ref) : _eoEditorBinData(ref);
          if (!pdf) printArgs = _eoWithSheetsOfPrintPanel(_eoWithSheetLocale(ref, {}), picked);
        } catch(e) {
          snapshotError = e || new Error('Quick print could not read the document');
        }
      }
      if (previous) {
        await previous.done.catch(function(){});
        if (_getEditor().editor !== ref.editor) return;
        wasModified = _eoUnsavedChanges;
      }
      if (snapshotError) throw snapshotError;
      if (invalidCopies) throw new Error('Invalid direct print copy count');
      if (panel && !printerName) throw new Error('No printer selected');
      if ((panel || systemDialog) && parsed.printOptions && parsed.printOptions.selection) {
        selectionError = new Error('Unsupported print selection');
      }
      if (selectionError) throw selectionError;
      if (panel) {
        if (sheet) {
          pages = sheet.pages;
        } else if (pages === 'all') {
          pages = undefined;
        } else if (typeof pages !== 'string' || !pages.trim()) {
          selectionError = new Error('Missing print page range');
          throw selectionError;
        }
      }
      // A failed exit from Final or Original can leave a partially undone
      // document. Never serialize that intermediate state for printing.
      if (ref.editor.__eoReviewViewNotLeft) throw new Error('Review view exit failed');
      // A save may advance the saved marker without moving the history point.
      // Page numbers belong to the revision visible when the panel was used.
      if (printRevision && (quickWindows || pages !== undefined) && !_eoSameRevision(printRevision)) {
        if (quickWindows) throw new Error('The document changed while quick print waited for a save');
        selectionError = new Error('The document changed after pages were selected');
        throw selectionError;
      }
      if (quickWindows && (!printerName || chosenAtStart)) {
        var queues = window._eoWindowsPrinters(await invoke('list_printers'));
        if (_getEditor().editor !== ref.editor) return;
        if (ref.editor.__eoReviewViewNotLeft) throw new Error('Review view exit failed');
        printerName = chosenAtStart || queues.current;
        if (!queues.list.some(function(row) { return row.name === printerName; })) {
          throw new Error('No available printer for quick print');
        }
      }
      // The backend keeps the PDF it wrote; the two commands below take no path.
      if (pdf) {
        // A PDF prints as itself, with the editor's changes applied.
        var conversion = invoke('print_document', {
          pdfChanges: snapshot === undefined ? _eoPdfChanges(ref) : snapshot
        });
        snapshot = undefined;
        await conversion;
      } else {
        if (sheet && sheet.active !== undefined &&
            (sheet.active !== ref.editor.asc_getActiveWorksheetIndex() ||
             sheet.id !== ref.editor.asc_getActiveWorksheetId())) {
          selectionError = new Error('The selected sheet is no longer active');
          throw selectionError;
        }
        var writing = _eoWriteEditorBin(ref, snapshot);
        snapshot = undefined;
        await writing;
        if (!printArgs) {
          printArgs = _eoWithSheetLocale(ref, {});
          if (sheet) _eoWithAllSheets(printArgs, sheet.type, sheet.ignore);
          else _eoWithSheetsOfPrintPanel(printArgs, picked);
        }
        await invoke('print_document', printArgs);
      }

      if (printerName && !systemDialog) {
        var job = { printer: printerName };
        if (copies !== undefined) job.copies = copies;
        if (pages !== undefined) job.pages = pages;
        if (print.direct) {
          // Only print_output.pdf is needed now. Keep a pending ID even
          // for a clean document so native Close cannot remove that PDF.
          if (!begun) begun = _eoBeginSave(true);
          await _eoConfirmPrintRegistration(print, begun);
          if (_getEditor().editor !== ref.editor) return;
          print.delivering = true;
          print.releaseInput();
        }
        await invoke('print_to_printer', job);
      } else {
        var shown = await invoke('print_with_system_dialog', { requested: systemDialog });
        if (shown !== 'printed' && shown !== 'cancelled') {
          if (systemDialog) throw new Error('Windows print dialog unavailable');
          await invoke('open_pdf_viewer');
        }
      }

      _eoReportPrintEnd(ref, 0, wasModified);
    } catch(e) {
      window._eoLog('[EO] Print: ERROR: ' + (e.message || e));
      failure = e;
      _eoReportPrintEnd(ref, 1, wasModified);
    } finally {
      snapshot = undefined;
      _eoEndPrint(print);
      // Drop the local counter now. If registration timed out, the
      // backend release can finish later without delaying the error.
      var release = _eoEndSave(begun, print.direct);
      if (!print.registrationTimedOut) await release;
    }
    // After the print has ended: a save that waited for it does not also
    // wait for this dialog to be closed.
    if (failure) await _eoTellPrintFailed(failure, invalidCopies, failure === selectionError);
  },
  IsSupportNativePrint: () => true,

  onDocumentModifiedChanged: _eoSetModified,
  getViewportSettings: function() {
    return { widgetType: 'window' };
  },

  SetDocumentName: (name) => {
    // sdkjs calls this with LocalFileGetSourcePath(), which is empty here;
    // an empty name must not overwrite the title set on open and Save As.
    if (typeof name !== 'string' || !name.trim()) return;
    invoke('set_window_title', { name }).catch(function(){});
  },

  execCommand: function(cmd, param) {
    if (cmd === 'saveas') {
      window.AscDesktopEditor.LocalFileSave('saveas=true;', '', undefined, 0, '{}');
    } else if (cmd === 'title:button') {
      try {
        var btn = JSON.parse(param);
        if (btn.click === 'home') {
          _eoRequestClose(false);
        }
      } catch(e) {}
    } else if (cmd === 'go:folder') {
      _eoRequestClose(false);
    } else if (cmd === 'open:recent') {
      try {
        var recent = JSON.parse(param);
        // LocalFileOpen opens it in a new window when a document is open.
        if (recent && recent.path) _eoOpenRecent(recent.path);
      } catch(e) {
        window._eoLog('[EO] open:recent parse error: ' + (e.message || e));
      }
    } else if (cmd === 'create:new') {
      _eoCreateNew(param);
    } else if (cmd === 'recent:forget') {
      invoke('clear_recent_files').then(function() {
        window.AscDesktopEditor.LocalFileRecents();
      }).catch(function(e) {
        window._eoLog('[EO] recent:forget error: ' + (e.message || e));
      });
    } else if (cmd === 'editor:event') {
      try {
        var evt = JSON.parse(param);
        if (evt.action === 'file:open') {
          window.AscDesktopEditor.LocalFileOpen();
        } else if (evt.action === 'file:close') {
          _eoRequestClose(false);
        }
      } catch(e) {
        window._eoLog('[EO] execCommand parse error: ' + e.message);
      }
    }
    return '';
  },

  LoadFontBase64: function(fontId) {
    try {
      // x2t serializes Windows extended paths as /?/C:/... in AllFonts.js.
      // Normalize them before routing through the native protocol handler.
      if (fontId && /^\/\?\/[A-Za-z]:\//.test(fontId)) {
        fontId = fontId.substring(3);
      }
      var xhr = new XMLHttpRequest();
      xhr.open('GET', window._eoFontUrl(fontId), false);
      xhr.responseType = 'arraybuffer';
      xhr.send(null);
      if (xhr.status === 200) {
        var bytes = new Uint8Array(xhr.response);
        var binary = '';
        for (var i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]);
        window[fontId] = bytes.length + ';' + btoa(binary);
      }
    } catch(e) {}
  },

  LocalFileSaveChanges: function(changes, deleteIndex, count) {
    // sdkjs joins the batch with the literal sequence "," and only hands over
    // the raw array past 100000 changes (common/Local/common.js:405-409).
    // Splitting here is what makes both branches reach Rust as the same array
    // instead of two different encodings of the same thing.
    var list;
    if (typeof changes === 'string') {
      list = changes.length ? changes.split('","') : [];
    } else {
      list = changes || [];
    }
    // An empty batch is not noise: a save and an undo both arrive as one, and
    // the index they carry is the whole message.
    invoke('save_changes', {
      changes: list,
      deleteIndex: (deleteIndex === undefined ? null : deleteIndex),
      count: count
    }).catch(function(){});
  },

  OnSave: function() {},

  GetInstallPlugins: () => JSON.stringify([
    { url: '', pluginsData: [] },
    { url: '', pluginsData: [] }
  ]),

  IsSignaturesSupport: () => false,
  IsProtectionSupport: () => false,
  isBlockchainSupport: () => false,
  SpellCheck: function(json) { SpellCheckBridge.check(json); },
  // "Add dictionary…" in the editor's no-dictionary tip (web-apps patch 0011):
  // the same dialog as "Add spell check language…" on the start screen.
  AddSpellCheckDictionary: function() { return window._eoAddLanguage(); },
  SetFullscreen: function(fullscreen) {
    _eoSetPresentationFullscreen(!!fullscreen);
  },
  endReporter: function() {
    _eoSetPresentationFullscreen(false);
  },
  // The slide editor relays pen strokes and presenter commands to a separate
  // presenter window through this call. There is no such window here, so
  // dropping them is correct; without the stub the call throws a TypeError
  // inside onMouseDown and the editor stops accepting edits.
  sendToReporter: function() {},
  ConsoleLog: (msg) => console.log('[EO]', msg),

  NativeViewerOpen: function() {},
  SetAdvancedOptions: function() {},
  LocalFileRecoverFolder: () => '',
  LocalFileRemoveRecoverFolder: function() {},
  InitRecoverFolder: function() {},
  GetRecoverFolder: () => '',
  // Desktop.js asks for the list once the editor is ready and expects the shell
  // to answer through window.onupdaterecents in the editor frame. Each editor
  // then keeps only the formats it can open (utils.matchFileFormat), so the
  // same payload serves all three; its format ids are x2t's, the ones
  // detect_format already returns on the Rust side.
  LocalFileRecents: function() {
    invoke('recent_files_state').then(function(state) {
      var files = (state && state.enabled && state.files) ? state.files : [];
      var payload = files.map(function(file, index) {
        return { id: index, path: file.path, type: file.fileType };
      });
      var ref = _getEditor();
      var target = ref.ew && typeof ref.ew.onupdaterecents === 'function' ? ref.ew : null;
      if (!target) {
        window._eoLog('[RECENT] editor list skipped: onupdaterecents unavailable');
        return;
      }
      target.onupdaterecents(payload);
      window._eoLog('[RECENT] editor list sent: entries=' + payload.length);
    }).catch(function(e) {
      window._eoLog('[EO] LocalFileRecents error: ' + (e.message || e));
    });
  },
  LocalFileRecover: function() {},
  // Not a stub any more: a non-zero answer here is the whole reason a recovered
  // document reports itself as modified. Have_Changes(undefined, true), the
  // query that feeds onDocumentModifiedChanged (word/Local/api.js), looks at
  // nothing else.
  LocalFileGetOpenChangesCount: function() { return _eoOpenChangesCount; },
  LocalFileGetOpenChanges: function() { return ''; },
  LocalFileSetOpenChangesCount: function(count) { _eoOpenChangesCount = count | 0; },
  CanShare: function() { return false; },
  IsViewer: function() { return false; },
};

window.RendererProcessVariable = {
  theme: { current: 'light', system: 'disabled' },
  localthemes: [],
};

window.DesktopAfterOpen = window.DesktopAfterOpen || function(editor) {};

window.UpdateInstallPlugins = window.UpdateInstallPlugins || function() {};

listen('file-opened', (event) => {
  if (event.payload && event.payload.data) {
    _loadEditorBin(event.payload.data, event.payload.path, { path: event.payload.path });
  }
});

// The local SDK's recovery timer calls asc_Save(true) synchronously. It can
// prepend a history description and report the same edits as modified again.
// Send that batch before taking the dialog snapshot. Keep comparing the full
// revision afterwards, even when only the modified notification changed.
function _eoFlushCloseRecovery(ref, waitingForPrint) {
  var api = ref.editor;
  var type = window.AscDesktopEditor._currentDocType;
  if (type !== 'word' && type !== 'slide' && type !== 'cell') return;
  if (!api || api.canSave !== true || api.IsUserSave !== false || api.__eoReviewViewNotLeft) return;
  if (_eoWrites.size || (_eoSavesPending && !waitingForPrint)) return;
  if (!ref.history || typeof ref.history.Is_UserSaveMode !== 'function' ||
      !ref.history.Is_UserSaveMode()) return;
  // Spreadsheet asc_Save closes the active cell even on a recovery save.
  // Match the spreadsheet timer's exclusions before calling it.
  if (type === 'cell') {
    if (_eoEditingCell || !api.asc_getCellEditMode || !api.asc_getIsTrackShape) return;
    if (api.asc_getCellEditMode() || api.asc_getIsTrackShape()) return;
  }
  if (!_eoHasPendingChanges(api)) return;
  try {
    api.asc_Save(true);
    return ref.history.ForceSave && ref.history.SavedIndex === ref.history.Index;
  } finally {
    // Recovery alone cannot make this an unmodified document.
    if (_eoSameEditor(ref) && !window.AscDesktopEditor._isModified) _eoRestoreModified(true);
  }
}

// After undo and a new edit, ForceSave can keep Have_Changes(true) true
// even for the point just sent to recovery. Skip only those repeated ticks
// during the print wait or prompt. A new edit must still reach recovery.
async function _eoWithCloseRecovery(ref, repeatRecovery, wait) {
  var api = ref.editor;
  var tick = api && api._autoSaveInner;
  var own = api && Object.prototype.hasOwnProperty.call(api, '_autoSaveInner');
  function recoverNewEdits() {
    if (ref.history.SavedIndex !== ref.index || !_eoSameRevision(ref)) {
      return tick.apply(this, arguments);
    }
  }
  try {
    if (repeatRecovery && typeof tick === 'function') api._autoSaveInner = recoverNewEdits;
    return await wait();
  } finally {
    if (api && api._autoSaveInner === recoverNewEdits) {
      if (own) api._autoSaveInner = tick;
      else delete api._autoSaveInner;
    }
  }
}

// All four exits share the first request and its destination. sdkjs calls
// LocalFileSave synchronously for a normal user save. A refusal or a deferred
// start provides no write to wait for and must leave the editor open.
var _closeDialogOpen = false;
async function _eoRequestClose(closeWindow) {
  if (_closeDialogOpen) return;
  _closeDialogOpen = true;
  try {
    var revision = _eoRevision();
    var serial = _eoSaveSerial;
    // A print may itself be queued behind a picker. The write leaves
    // _eoWrites before the print ends, but its result still governs Quit.
    var writes = Array.from(_eoWrites);
    var repeatRecovery = false;
    var print = _eoPrintRunning;
    if (print && _isWindows && !writes.length && window.AscDesktopEditor._isModified) {
      // The print itself can be counted as pending. Send recovery before
      // taking the snapshot so a timer tick cannot invalidate this close.
      repeatRecovery = _eoFlushCloseRecovery(revision, true);
      if (!_eoSameEditor(revision) || serial !== _eoSaveSerial || print !== _eoPrintRunning) return;
      revision = _eoRevision();
      await _eoWithCloseRecovery(revision, repeatRecovery, function() { return print.ended; });
    } else if (print) await print.ended;
    if (!_eoSameRevision(revision) || serial !== _eoSaveSerial) return;

    var discard = false;
    if (!writes.length && _eoHasUnsavedChanges()) {
      repeatRecovery = repeatRecovery || _eoFlushCloseRecovery(revision);
      if (!_eoSameEditor(revision) || serial !== _eoSaveSerial || _eoPrintRunning) return;
      revision = _eoRevision();
      var buttons = { yes: _t('shortcutSave'), no: _t('dontSave'), cancel: _t('languageKeep') };
      var choice = await _eoWithCloseRecovery(revision, repeatRecovery, function() {
        return window.__TAURI__.dialog.message(_t('saveBeforeClose'), {
          title: _t('unsavedChanges'), kind: 'warning', buttons: buttons
        });
      });
      if (!_eoSameRevision(revision) || serial !== _eoSaveSerial || _eoPrintRunning) return;
      // Tauri returns the exact custom label. Esc, dismissal and unknown
      // results never authorize discarding the document.
      discard = choice === buttons.no;
      if (!discard) {
        if (choice !== buttons.yes || !revision.editor) return;
        // The Final/Original preview is a temporary point, never the
        // document to serialize (the same rule as a manual Save As).
        if (revision.editor.__eoReviewViewNotLeft) return await _eoTellReviewViewNotLeft();
        if (_eoReviewViewDocument(revision.editor)) return await _eoTellSaveRefusedInReviewView();
        if (_eoEditingCell && (!revision.editor.asc_closeCellEditor() || _eoEditingCell)) return;
        if (_getEditor().editor !== revision.editor) return;
        // A refused save can still have cleared the SDK's modified flag.
        try {
          revision.editor.asc_Save();
        } finally {
          if (!_eoWrites.size && _getEditor().editor === revision.editor) _eoRestoreModified(true);
        }
        writes = Array.from(_eoWrites);
        if (!writes.length) return;
        revision = _eoRevision();
        serial = _eoSaveSerial;
      }
    }
    if (writes.length) {
      var results = await Promise.all(writes);
      if (!results.every(function(saved) { return saved === true; })) return;
    }
    if (!_eoSameRevision(revision) || serial !== _eoSaveSerial || _eoWrites.size || _eoSavesPending) return;
    if (!discard && _eoHasUnsavedChanges()) return;
    if (closeWindow) await invoke('force_close');
    else await _forceReload();
  } catch (e) {
    window._eoLog('[EO] close cancelled: ' + ((e && e.message) || e));
  } finally {
    _closeDialogOpen = false;
  }
}

listen('confirm-close', function() { return _eoRequestClose(true); });

async function _eoOpenGranted(file) {
  if (_eoIsMarkdownPath(file.name)) {
    _eoOpenMarkdown(file);
    return;
  }
  var openId = _eoOpenPhases.begin();
  _eoShowOpening(_eoOpeningFileText(file.name));

  try {
    if (window._openEditor) {
      await _eoOpenWithEditor(file, openId);
      return;
    }
    var b64data = await invoke(_eoOpenCommandForPath(file.name), { token: file.token, openId: openId });
    _eoOpenPhases.mark('result');
    window._pendingFileData = { data: b64data, path: file.name, name: file.name };
    // Converting did not need the font cache; the editor does.
    await _eoWaitForFonts();
    window._eoLog('[OPEN] WARN: editor launcher unavailable, using fallback');
    // The fallback never reaches openEditor, which is what hides it.
    _eoHideOpening();
    window.AscDesktopEditor.LocalFileOpen(file);
  } catch(e) {
    window._eoLog('[EO] open-file: conversion failed: ' + (e.message || e));
    _eoOpenPhases.end();
    _eoHideOpening();
    await _eoShowOpenError(e);
  }
}

// The template a new document in this page started from, without its
// extension: the first Save As offers that name in the format it saves.
var _eoTemplateBaseName = null;

function _eoWithoutExtension(name) {
  var text = String(name || '');
  var dot = text.lastIndexOf('.');
  if (dot <= 0) return text;
  return text.slice(0, dot);
}

// Only a name, never a folder: pick_save_target's suggestedName.
function _eoSuggestedSaveName(filters) {
  if (!_eoTemplateBaseName) return null;
  var first = filters && filters[0];
  var ext = first && first.extensions && first.extensions[0];
  if (!ext) return null;
  return _eoTemplateBaseName + '.' + ext;
}

function _eoNewDocumentName(docType) {
  if (docType === 'cell') return _t('newSpreadsheet');
  if (docType === 'slide') return _t('newPresentation');
  return _t('newDocument');
}

// A new document from a template: the editor gets the template's content with
// no file behind it (create_from_template), and the title of any new document.
async function _eoCreateFromTemplate(file) {
  var docType = _eoDocTypeForPath(file.name);
  var openId = _eoOpenPhases.begin();
  _eoShowOpening(_eoOpeningFileText(file.name));
  try {
    var b64data = await invoke('create_from_template', { token: file.token, openId: openId });
    _eoOpenPhases.mark('result');
    _eoTemplateBaseName = _eoWithoutExtension(file.name);
    window._pendingFileData = {
      data: b64data, path: null, name: _eoNewDocumentName(docType), sourceName: file.name
    };
    await _eoWaitForFonts();
    if (!window._openEditor) {
      window._eoLog('[OPEN] editor launcher unavailable: no new document from ' + file.name);
      _eoOpenPhases.end();
      _eoHideOpening();
      return;
    }
    window._openEditor(docType);
  } catch(e) {
    window._eoLog('[EO] new from template: conversion failed: ' + (e.message || e));
    _eoOpenPhases.end();
    _eoHideOpening();
    await _eoShowOpenError(e);
  }
}
window._eoCreateFromTemplate = _eoCreateFromTemplate;

// The start screen's New from template.
async function _eoNewFromTemplate() {
  if (_eoIsOpening()) return;
  var file = await invoke('pick_template', { templates: _t('templates') });
  if (!file) return;
  // As for a template the system hands over: here, or in a new window if a
  // document was opened during the dialog.
  await window.AscDesktopEditor.LocalFileOpen({ token: file.token, name: file.name, newDocument: true });
}
window._eoNewFromTemplate = _eoNewFromTemplate;

// The editors that offer File > New (editor-patches.js gives them createUrl).
var _EO_NEW_DOCUMENT_TYPES = ['word', 'cell', 'slide'];

function _eoIsNewDocumentType(docType) {
  return _EO_NEW_DOCUMENT_TYPES.indexOf(docType) >= 0;
}

// File > New, Ctrl+N and File > Create from template in an editor, as web-apps
// sends them: 'word', 'cell', 'slide', or 'template:' and one of those. The new
// document opens in another window; this one is left as it is.
function _eoCreateNew(request) {
  var text = String(request || '');
  if (_eoIsOpening()) {
    window._eoLog('[EO] create:new ignored: an open is in progress');
    return;
  }
  var fromTemplate = text.indexOf('template:') === 0;
  var docType = fromTemplate ? text.slice('template:'.length) : text;
  if (!_eoIsNewDocumentType(docType)) {
    window._eoLog('[EO] create:new ignored: unknown type ' + text);
    return;
  }
  // Any template: the dialog does not filter by the editor's type.
  if (fromTemplate) {
    _eoNewFromTemplate();
    return;
  }
  _eoNewBlankInNewWindow(docType);
}

async function _eoNewBlankInNewWindow(docType) {
  try {
    await invoke('new_blank_in_new_window', { docType: docType });
  } catch (e) {
    window._eoLog('[EO] new blank document in a new window failed: ' + (e.message || e));
    await _eoShowNewWindowError();
  }
}

// Ctrl+N in an editor frame, called from its keydown handler. On Windows and
// macOS web-apps already turns it into create:new (Desktop.js); on Linux it
// does nothing, so the bridge does it there, and only there, so it never runs
// twice. Ctrl+Shift+N is left alone. True when the key was taken.
function _eoNewDocumentShortcut(e) {
  if (!_isLinux) return false;
  if (!e.ctrlKey || e.shiftKey || e.altKey || e.metaKey) return false;
  if (String(e.key).toLowerCase() !== 'n') return false;
  var docType = window.AscDesktopEditor._currentDocType;
  if (!_eoIsNewDocumentType(docType)) return false;
  e.preventDefault();
  e.stopPropagation();
  _eoCreateNew(docType);
  return true;
}
window._eoNewDocumentShortcut = _eoNewDocumentShortcut;

// A window that File > New started in another one begins with a blank
// document of that type, as the start screen's buttons do.
async function _eoStartPendingBlank() {
  var docType = null;
  try {
    docType = await invoke('take_pending_blank_document');
  } catch (e) {
    window._eoLog('[EO] pending blank document unavailable: ' + (e.message || e));
    return;
  }
  if (!_eoIsNewDocumentType(docType)) return;
  // Something already opens here: the blank document goes to another window
  // rather than replace it.
  if (_eoIsOpening() || !_eoOpensHere()) {
    window._eoLog('[EO] blank document: this window is busy, starting it in a new one');
    await _eoNewBlankInNewWindow(docType);
    return;
  }
  if (!window._eoNewBlankHere) {
    window._eoLog('[EO] blank document: editor launcher unavailable');
    return;
  }
  window._eoLog('[EO] starting with a blank document: ' + docType);
  window._eoNewBlankHere(docType);
}

// The files waiting in the backend: the launch argument, and on macOS the
// files the Finder hands over (pending_open.rs). One drain at a time takes
// them one by one, and LocalFileOpen decides between this window and a new
// one. An open in progress is waited for, so no file is dropped.
var _eoDraining = false;
var _eoDrainAgain = false;
async function _eoDrainPendingOpens() {
  if (_eoDraining) {
    _eoDrainAgain = true;
    return;
  }
  _eoDraining = true;
  try {
    do {
      _eoDrainAgain = false;
      while (await _eoOpenNextPending()) {}
    } while (_eoDrainAgain);
  } catch(e) {
    window._eoLog('[EO] open-file: pending file unavailable: ' + (e.message || e));
  } finally {
    _eoDraining = false;
  }
}

// False when nothing was waiting or another page is about to replace this
// one: that page takes what is still waiting when it loads.
async function _eoOpenNextPending() {
  if (_eoLeavingPage) return false;
  var file = await invoke('take_pending_open_file');
  if (!file) return false;
  await window.AscDesktopEditor.LocalFileOpen(file);
  return true;
}

// An event emitted by the backend at startup is lost if no listener exists yet,
// so the page drains the queue once DOMContentLoaded guarantees the later
// scripts (and window._eoOpenPath) have run. Events before that only add to
// the queue that this first drain collects. A blank document the window was
// started with goes first: its opening indicator makes the files wait.
var _eoPageReady = false;
async function _eoTakePendingOpenFile() {
  _eoWaitForFonts();
  await _eoStartPendingBlank();
  _eoPageReady = true;
  _eoDrainPendingOpens();
}

listen('pending-open-file', function() {
  if (!_eoPageReady) return;
  _eoDrainPendingOpens();
});
if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', _eoTakePendingOpenFile);
} else {
  _eoTakePendingOpenFile();
}
