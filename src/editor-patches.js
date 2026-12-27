    const startScreen = document.getElementById('start-screen');


    // MenuItem.setCaption writes to the last child. Generated text keeps
    // that node intact and does not add a focus target or a click target.
    function _installMenuShortcuts(win) {
      var doc = win.document;
      if (doc.getElementById('eo-menu-shortcuts')) return;
      var rows = window._eoEditorShortcuts(window.AscDesktopEditor._currentDocType);
      var selector = rows.map(function(row) { return row.selector; }).join(',');
      var style = doc.createElement('style');
      style.id = 'eo-menu-shortcuts';
      style.textContent =
        'a[data-eo-key]::after { content: attr(data-eo-key); padding-inline-start: 1em;' +
        ' white-space: nowrap; font-size: 0.92em; pointer-events: none; }' +
        '.fm-btn > a[data-eo-key]::after { margin-inline-start: auto; flex: none; }';
      doc.head.appendChild(style);

      // Save can be reassigned or cleared. Use the same live controller
      // as the toolbar, leaving the desktop shortcuts and preferences alone.
      var shortcuts;
      function saveKeys(row) {
        if (!shortcuts) {
          var app = win.DE || win.SSE || win.PE || win.PDFE;
          if (!app || !app.getController) return row;
          shortcuts = app.getController('Common.Controllers.Shortcuts');
          if (!shortcuts) return row;
          shortcuts.updateShortcutHints({ Save: { applyCallback: refreshSave } });
        }
        var visible = shortcuts.getShortcutsByActionType('Save');
        if (!visible) return row;
        if (!visible.length) return null;
        var mac = /Mac/.test(navigator.platform);
        var binding = visible[0];
        var key = binding.keys[binding.keys.length - 1];
        var combo = binding.ascShortcut;
        var modifiers = [];
        var symbols = '';
        function modifier(active, name, symbol) {
          if (!active) return;
          modifiers.push(name);
          symbols += symbol;
        }
        modifier(combo.asc_IsCtrl(), 'Control', '⌃');
        modifier(combo.asc_IsAlt(), 'Alt', '⌥');
        modifier(combo.asc_IsShift(), 'Shift', '⇧');
        modifier(combo.asc_IsCommand(), 'Meta', '⌘');
        var ariaKey = key.replace(/^Num /, '');
        if (ariaKey === '+') ariaKey = 'plus';
        return {
          display: mac ? symbols + key : binding.keys.join('+'),
          aria: modifiers.concat(ariaKey).join('+')
        };
      }

      function annotate(node) {
        var row = rows.find(function(item) { return node.matches(item.selector); });
        if (!row) return;
        var link = node.closest('a');
        var keys = row.label === 'shortcutSave' ? saveKeys(row) : row;
        if (!keys) {
          link.removeAttribute('data-eo-key');
          link.removeAttribute('aria-keyshortcuts');
          return;
        }
        link.setAttribute('data-eo-key', keys.display);
        link.setAttribute('aria-keyshortcuts', keys.aria);
      }

      // Context menus are created on demand. Inspect only inserted subtrees,
      // including the case where the icon arrives after its link.
      function added(node) {
        if (node.nodeType !== 1) return;
        if (node.matches(selector)) annotate(node);
        if (node.childElementCount) node.querySelectorAll(selector).forEach(annotate);
      }
      var observer = new win.MutationObserver(function(records) {
        records.forEach(function(record) { record.addedNodes.forEach(added); });
      });
      observer.observe(doc.body, { childList: true, subtree: true });
      function refreshSave() {
        doc.querySelectorAll('#fm-btn-save > a').forEach(annotate);
      }
      doc.querySelectorAll(selector).forEach(annotate);
    }

    function _installFrameDiagnostics(win) {
      try {
        if (!win || !win.document) return;
        // Keyed on the document, like installPinchZoomGuard: the frame is first
        // injected on its initial about:blank and then navigates to the editor.
        // A window-keyed flag outlived that document and blocked reinstallation.
        var doc = win.document;
        if (doc.__eoDiagnosticsInstalled) return;
        doc.__eoDiagnosticsInstalled = true;

        // Drop the handlers of an earlier document so a reused window logs once.
        if (win._eoFrameErrorHandler) {
          win.removeEventListener('error', win._eoFrameErrorHandler, true);
          win.removeEventListener('unhandledrejection', win._eoFrameRejectHandler);
        }
        win._eoFrameErrorHandler = function(event) {
          _log('[IFRAME-ERROR]', window._eoDescribeErrorEvent(event));
        };
        win._eoFrameRejectHandler = function(event) {
          _log('[IFRAME-REJECT]', event.reason || 'unknown');
        };

        // Capture phase: resource load failures inside the frame do not bubble.
        win.addEventListener('error', win._eoFrameErrorHandler, true);
        win.addEventListener('unhandledrejection', win._eoFrameRejectHandler);

        if (window._eoLogCspViolation) {
          win.addEventListener('securitypolicyviolation', window._eoLogCspViolation);
        }

        var frameSource = '';
        try {
          frameSource = window._eoSafeSource ?
            window._eoSafeSource(win.location.href) : win.location.pathname;
        } catch(e) {}
        // The frame element's id tells SDK-created helper iframes (e.g. sdkjs's
        // asc_pasteFrame, whose document.write inherits the editor URL) apart
        // from the real editor iframe, which shares the same source path.
        var frameId = '';
        try {
          if (win.frameElement) {
            frameId = ' id=' + (win.frameElement.id || win.frameElement.name || '(anonymous)');
          }
        } catch(e) {}
        _log('[EO] iframe diagnostics installed: source=' + frameSource + frameId);
      } catch(e) {
        _log('[EO] iframe diagnostics install failed: ' + (e.message || e));
      }
    }

    // sdk_min and sdk_all are marked when the editor frame has evaluated each
    // part of sdkjs, seen from a global that part defines: word/api.js,
    // cell/api.js and slide/api.js export the editor's API in the min part, and
    // common/openxml.js exports openXml in the rest. With the release frontend
    // the parts are the bundles sdk-all-min.js and sdk-all.js; with the develop
    // frontend of the Dev Builds, the same files of sdkjs loaded one by one.
    // The PDF editor runs the word sdkjs. Keyed on the document type the
    // editor was opened with.
    var SDK_PHASE_GLOBALS = {
      word:  { sdk_min: ['Asc', 'asc_docs_api'],    sdk_all: ['AscCommon', 'openXml'] },
      pdf:   { sdk_min: ['Asc', 'asc_docs_api'],    sdk_all: ['AscCommon', 'openXml'] },
      cell:  { sdk_min: ['Asc', 'spreadsheet_api'], sdk_all: ['AscCommon', 'openXml'] },
      slide: { sdk_min: ['Asc', 'asc_docs_api'],    sdk_all: ['AscCommon', 'openXml'] },
    };
    var SDK_PHASES = ['sdk_min', 'sdk_all'];

    // The docs API names the editor's iframe frameEditor. sdkjs's helper
    // frames, such as asc_pasteFrame, reach the bridge too and are not watched.
    function _isEditorFrame(win) {
      try {
        var frame = win.frameElement;
        if (!frame) return false;
        return frame.name === 'frameEditor';
      } catch(e) {
        return false;
      }
    }

    function _sdkGlobalDefined(win, path) {
      var owner = win[path[0]];
      if (!owner) return false;
      return owner[path[1]] !== undefined;
    }

    // One poll per editor frame element, which stays while its window goes
    // from about:blank to the editor: either can be the first contact. It
    // reads the frame's current window on every turn and stops once both
    // phases are marked, when the open ends (document_ready ends it), or
    // after 30 s. A failure here never stops the bridge from being injected.
    function _installSdkPhaseMarks(win) {
      try {
        if (!_isEditorFrame(win)) return;
        var frame = win.frameElement;
        if (frame.__eoSdkPhaseWatch) return;
        frame.__eoSdkPhaseWatch = true;
        var globals = SDK_PHASE_GLOBALS[window.AscDesktopEditor._currentDocType];
        if (!globals) return;
        var next = 0;
        var interval = setInterval(function() {
          try {
            if (!window._eoOpenPhases.inProgress()) {
              clearInterval(interval);
              return;
            }
            var current = frame.contentWindow;
            while (next < SDK_PHASES.length && _sdkGlobalDefined(current, globals[SDK_PHASES[next]])) {
              window._eoOpenPhases.mark(SDK_PHASES[next]);
              next += 1;
            }
            if (next === SDK_PHASES.length) clearInterval(interval);
          } catch(e) {
            clearInterval(interval);
          }
        }, 10);
        setTimeout(function() { clearInterval(interval); }, 30000);
      } catch(e) {}
    }

    // sdkjs names the document canvases id_viewer and id_viewer_overlay in the
    // word and slide editors, and ws-canvas* in the spreadsheet. Two callers
    // need this test from different starting points: the GTK pinch hit test
    // from an element found by coordinate, the ctrl+wheel guard from an event
    // target. Keeping the prefixes in one place keeps the two in step.
    function _eoOverDocumentCanvas(el) {
      while (el) {
        var id = el.id || '';
        if (id.indexOf('id_viewer') === 0 || id.indexOf('ws-canvas') === 0) return true;
        el = el.parentElement;
      }
      return false;
    }

    // The pinch is claimed for the whole window so it can never scale the
    // interface, but it should only zoom when it lands on the document itself,
    // not the toolbar, rulers, slide thumbnails or notes pane. Coordinates
    // arrive in top-frame client pixels, so they are rebased onto the editor
    // iframe before the hit test.
    function _eoPinchOverDocument(x, y) {
      var ew = window.AscDesktopEditor && window.AscDesktopEditor._editorWindow;
      if (!ew || !ew.document || typeof x !== 'number' || typeof y !== 'number') return false;
      var fx = x, fy = y;
      var frame = ew.frameElement;
      if (frame && frame.getBoundingClientRect) {
        var r = frame.getBoundingClientRect();
        if (x < r.left || x >= r.right || y < r.top || y >= r.bottom) return false;
        fx = x - r.left;
        fy = y - r.top;
      }
      return _eoOverDocumentCanvas(ew.document.elementFromPoint(fx, fy));
    }

    // Called from the GTK pinch handler in main.rs, which runs eval against the
    // top frame. The editor api lives in the iframe, so the lookup goes through
    // the bridge's editor window handle. step is a zoom percentage delta, and
    // x/y are where the gesture is, in top-frame client pixels.
    //
    // The step is deliberately a relative nudge rather than an absolute target
    // derived from the gesture's total scale. GDK reports scale relative to the
    // start of a gesture, and gesture boundaries have to be guessed from a gap
    // between event timestamps because gdk 0.18 mis-generates the phase
    // accessor as is_phase() -> bool, collapsing begin, update, end and cancel
    // into one value. A missed boundary makes an absolute target snap the
    // document back to the zoom it had before the previous gesture, while a
    // relative nudge just costs one step.
    window.__eoPinchZoom = function(step, x, y) {
      try {
        if (!_eoPinchOverDocument(x, y)) return;
        var ew = window.AscDesktopEditor && window.AscDesktopEditor._editorWindow;
        var api = ew && ew.Asc && ew.Asc.editor;
        if (!api) return;
        if (api.WordControl && typeof api.zoom === 'function') {
          var current = api.WordControl.m_nZoomValue || 100;
          api.zoom(Math.max(25, Math.min(500, current + step)));
        } else if (typeof api.asc_getZoom === 'function' && typeof api.asc_setZoom === 'function') {
          // Spreadsheets have no WordControl and take a factor, not a percent.
          var factor = api.asc_getZoom() || 1;
          api.asc_setZoom(Math.max(0.25, Math.min(5, factor + step / 100)));
        }
      } catch(e) {
        window._eoLog('[EO] pinch zoom forward failed: ' + (e.message || e));
      }
    };

    // Ctrl+wheel would otherwise trigger the webview's own page zoom, which
    // scales the toolbar and panels along with the document. The official
    // desktop app does not have this problem because its CEF shell never wires
    // zoom to the gesture; suppressing it is the shell's job, and for this
    // wrapper that means doing it here. sdkjs only cancels ctrl+wheel over its
    // own canvases, so anything over the pasteboard, rulers or toolbar escapes.
    //
    // This covers mouse ctrl+wheel everywhere, and pinch on WKWebView, which
    // reports it as gesture events. It does not cover trackpad pinch on
    // Wayland: that arrives as a GDK_TOUCHPAD_PINCH event which WebKitGTK
    // consumes before the DOM sees anything, so it is handled in main.rs.
    //
    // Capture on the window runs before any listener in the frame. Off the
    // canvases it also stops propagation, so the web-apps document handler
    // cannot zoom the document from the toolbar, rulers or pasteboard either.
    var _eoSawCtrlWheel = false;
    function _eoGuardCtrlWheel(e) {
      if (!(e.ctrlKey || e.metaKey)) return;
      // Over the editor canvases sdkjs and web-apps zoom the document
      // themselves and cancel the default, so the event goes through untouched.
      if (_eoOverDocumentCanvas(e.target)) return;
      if (!_eoSawCtrlWheel) {
        _eoSawCtrlWheel = true;
        window._eoLog('[EO] pinch: ctrl+wheel reached the DOM, deltaY=' + e.deltaY);
      }
      e.preventDefault();
      e.stopPropagation();
    }

    function installPinchZoomGuard(win) {
      try {
        if (!win || !win.document) return;
        // Keyed on the document, not the window. The editor iframe is injected
        // while it is still about:blank and then navigates, which replaces the
        // document but keeps the window. A window-keyed flag left the listener
        // on the discarded about:blank document and blocked reinstallation on
        // the real editor document, so the guard was never live.
        var doc = win.document;
        if (doc.__eoPinchZoomGuard) return;
        doc.__eoPinchZoomGuard = true;

        var where = '';
        try { where = doc.location ? doc.location.href : '(no location)'; } catch(e) {}
        window._eoLog('[EO] pinch guard attached: ' + window._eoSafeSource(where));

        // On the window, not the document: Blink skips a node's legacy
        // mousewheel listeners when that node has any wheel listener, and
        // web-apps zooms the editors from a mousewheel listener on the document.
        // Passing the same function every time lets addEventListener drop the
        // repeat when the window outlives its about:blank document.
        win.addEventListener('wheel', _eoGuardCtrlWheel, { capture: true, passive: false });

        // WKWebView reports pinch as gesture events rather than ctrl+wheel.
        // gesturechange fires continuously for the duration of a pinch, so the
        // log is one-shot; logging each event would fill the file.
        var sawGesture = false;
        ['gesturestart', 'gesturechange', 'gestureend'].forEach(function(type) {
          doc.addEventListener(type, function(e) {
            if (!sawGesture) {
              sawGesture = true;
              window._eoLog('[EO] pinch: gesture events reached the DOM, first was ' + type);
            }
            if (e.preventDefault) e.preventDefault();
          }, { capture: true, passive: false });
        });
      } catch(e) {
        window._eoLog('[EO] pinch-zoom guard install failed: ' + (e.message || e));
      }
    }

    // Aspect-locked objects on a slide size change (#49). sdkjs scales X and Y
    // separately and records only the new sldSz in the history: its
    // changeSlideSizeFunction rescales every object without history, also on
    // undo, redo and when a co-author's change arrives. internalChangeSizes is
    // reached only by a fresh resize, so wrapping it lets the uniform fit be set
    // with the CXfrm setters in that same history point. Undo reverts the
    // setters first and then sldSz replays the exact inverse stretch.

    // Source without comments, so an uncompiled sdkjs reads like the bundle.
    function _eoCodeOf(fn) {
      return String(fn).replace(/\/\*[\s\S]*?\*\//g, '').replace(/\/\/[^\n]*/g, '');
    }

    // The fit relies on the original stretch being exactly invertible, so
    // anything but the known non-uniform behaviour leaves sdkjs untouched.
    function _eoAspectSelfTest(win) {
      var pres = win.AscCommonSlide && win.AscCommonSlide.CPresentation;
      var resize = pres && pres.prototype.internalChangeSizes;
      if (typeof resize !== 'function') {
        return 'CPresentation.prototype.internalChangeSizes is missing';
      }
      var code = _eoCodeOf(resize);
      var setAt = code.indexOf('setSldSz');
      if (setAt < 0 || code.indexOf('changeSlideSizeFunction', setAt) < 0) {
        return 'internalChangeSizes no longer calls setSldSz and then changeSlideSizeFunction';
      }
      var formats = win.AscFormat;
      var orig = formats.CShape.prototype.changeSize;
      if (typeof orig !== 'function') return 'CShape.prototype.changeSize is missing';
      if (_eoCodeOf(orig).indexOf('getNoChangeAspect') >= 0) {
        return 'CShape.prototype.changeSize reads the aspect lock';
      }
      if (!formats.CImageShape || formats.CImageShape.prototype.changeSize !== orig) {
        return 'CImageShape.prototype.changeSize is not CShape\'s';
      }
      // A locked fake 10x10 box at (10,10) with kw=2, kh=1, so a re-enabled
      // upstream aspect branch reads as uniform.
      var xfrm = {
        offX: 10, offY: 10, extX: 10, extY: 10,
        isNotNull: function() { return true; },
        setOffX: function(v) { this.offX = v; },
        setOffY: function(v) { this.offY = v; },
        setExtX: function(v) { this.extX = v; },
        setExtY: function(v) { this.extY = v; }
      };
      var fake = { spPr: { xfrm: xfrm }, group: null,
        getNoChangeAspect: function() { return true; } };
      try {
        orig.call(fake, 2, 1);
      } catch(e) {
        return 'changeSize self-test threw: ' + (e.message || e);
      }
      if (xfrm.offX === 20 && xfrm.offY === 10 && xfrm.extX === 20 && xfrm.extY === 10) {
        return null;
      }
      return 'changeSize self-test got off=(' + xfrm.offX + ',' + xfrm.offY + ') ext=(' +
        xfrm.extX + ',' + xfrm.extY + '), expected off=(20,10) ext=(20,10)';
    }

    function _eoMakeAspectResize(win, orig) {
      var formats = win.AscFormat;
      var stretch = formats.CShape.prototype.changeSize;
      // Recent fits per object, outside the history on purpose: undo needs
      // none of it, and it only lets a manual resize back to the previous
      // size restore the exact box instead of shrinking it again with min.
      var memo = new WeakMap();
      var MEMO_SIZE = 16;
      function isInverse(a, b) { return Math.abs(a * b - 1) <= 1e-6; }
      function near(a, b) { return Math.abs(a - b) <= 1e-6 * Math.max(1, Math.abs(b)); }
      function boxOf(x) {
        return { offX: x.offX, offY: x.offY, extX: x.extX, extY: x.extY };
      }
      function sameBox(a, b) {
        return near(a.offX, b.offX) && near(a.offY, b.offY) &&
          near(a.extX, b.extX) && near(a.extY, b.extY);
      }
      // Only values that change go through the setters, so the history and
      // co-authors get no empty changes.
      function setBox(x, b) {
        if (x.offX !== b.offX) x.setOffX(b.offX);
        if (x.offY !== b.offY) x.setOffY(b.offY);
        if (x.extX !== b.extX) x.setExtX(b.extX);
        if (x.extY !== b.extY) x.setExtY(b.extY);
      }
      // Tables only move, groups scale a child space of their own and charts
      // never report the lock: the fit is for objects that CShape's
      // changeSize stretches, and only top-level ones.
      function eligible(sp) {
        return !!sp && !sp.group &&
          (sp instanceof formats.CShape || sp instanceof formats.CImageShape) &&
          sp.changeSize === stretch &&
          typeof sp.getNoChangeAspect === 'function' && sp.getNoChangeAspect() &&
          !!sp.spPr && !!sp.spPr.xfrm && sp.spPr.xfrm.isNotNull();
      }
      // Slides only. Masters and layouts keep the stock stretch: their locked
      // pictures are often full-bleed backgrounds that a fit would leave as
      // a band across every slide.
      function collect(pres) {
        var found = [];
        var slides = pres.Slides || [];
        for (var i = 0; i < slides.length; i++) {
          var slide = slides[i];
          var tree = (slide && slide.cSld && slide.cSld.spTree) || [];
          var items = [];
          for (var j = 0; j < tree.length; j++) {
            var sp = tree[j];
            if (!eligible(sp)) continue;
            var tx = sp.txXfrm && sp.txXfrm.isNotNull() ? boxOf(sp.txXfrm) : null;
            items.push({ sp: sp, xfrm: sp.spPr.xfrm, box: boxOf(sp.spPr.xfrm), tx: tx });
          }
          if (items.length) found.push({ slide: slide, w: slide.Width, h: slide.Height, items: items });
        }
        return found;
      }
      function fit(item, kw, kh) {
        var sp = item.sp, x = item.xfrm, b = item.box;
        var list = memo.get(sp) || [];
        var hit = null;
        for (var i = list.length - 1; i >= 0; i--) {
          var e = list[i];
          if (isInverse(kw, e.kw) && isInverse(kh, e.kh) && sameBox(b, e.after)) {
            hit = e;
            break;
          }
        }
        var k = Math.min(kw, kh);
        var cx = b.offX + b.extX / 2, cy = b.offY + b.extY / 2;
        var target;
        if (hit) {
          target = hit.before;
        } else {
          // Upstream's commented branch: uniform size, scaled center.
          var w = b.extX * k, h = b.extY * k;
          target = { offX: cx * kw - w / 2, offY: cy * kh - h / 2, extX: w, extY: h };
        }
        setBox(x, target);
        // The text box keeps its place relative to the shape instead of being
        // stretched by kw/kh as the original does.
        var tx = sp.txXfrm, t = item.tx;
        if (tx && t && tx.isNotNull()) {
          if (hit && hit.beforeTx) {
            setBox(tx, hit.beforeTx);
          } else {
            var kt = hit ? (b.extX ? target.extX / b.extX : b.extY ? target.extY / b.extY : k) : k;
            var ncx = target.offX + target.extX / 2, ncy = target.offY + target.extY / 2;
            var tw = t.extX * kt, th = t.extY * kt;
            setBox(tx, {
              offX: ncx + (t.offX + t.extX / 2 - cx) * kt - tw / 2,
              offY: ncy + (t.offY + t.extY / 2 - cy) * kt - th / 2,
              extX: tw, extY: th
            });
          }
        }
        list.push({ kw: kw, kh: kh, before: b, beforeTx: t, after: boxOf(x) });
        if (list.length > MEMO_SIZE) list.shift();
        memo.set(sp, list);
        if (sp.recalcTransform) sp.recalcTransform();
      }
      return function() {
        var found = null;
        try {
          found = collect(this);
        } catch(e) {
          console.error('[EO] #49 aspect patch: ' + (e.message || e));
        }
        var result = orig.apply(this, arguments);
        if (!found) return result;
        try {
          for (var i = 0; i < found.length; i++) {
            var s = found[i];
            // Per slide, as Slide.changeSize computes its own factors.
            var kw = s.slide.Width / s.w, kh = s.slide.Height / s.h;
            if (!(kw > 0 && kh > 0 && isFinite(kw) && isFinite(kh)) || near(kw, kh)) continue;
            for (var j = 0; j < s.items.length; j++) fit(s.items[j], kw, kh);
          }
        } catch(e) {
          console.error('[EO] #49 aspect patch: ' + (e.message || e));
        }
        return result;
      };
    }

    function _installAspectResize(win) {
      var proto = win.AscCommonSlide.CPresentation.prototype;
      if (proto.internalChangeSizes && proto.internalChangeSizes._eoAspectWrapper) return;
      var problem = _eoAspectSelfTest(win);
      if (problem) {
        console.error('[EO] #49 aspect patch: ' + problem);
        return;
      }
      var wrapper = _eoMakeAspectResize(win, proto.internalChangeSizes);
      wrapper._eoAspectWrapper = true;
      proto.internalChangeSizes = wrapper;
      win._eoLog('[EO] #49 aspect patch installed');
    }

    // The limit is generous because a slow machine can take over half a
    // minute to bring the editor up. Only the main editor frame (named
    // frameEditor by the docs API) reports a timeout: helper frames such as
    // sdkjs's asc_pasteFrame share its URL but never load sdk-all.js.
    function _watchAspectResize(win, limitMs) {
      var done = false;
      var interval = setInterval(function() {
        try {
          if (!win.AscCommonSlide || !win.AscCommonSlide.CPresentation ||
              !win.AscFormat || !win.AscFormat.CShape) return;
          done = true;
          clearInterval(interval);
          _installAspectResize(win);
        } catch(e) {
          done = true;
          clearInterval(interval);
          console.error('[EO] #49 aspect patch: ' + (e.message || e));
        }
      }, 50);
      setTimeout(function() {
        clearInterval(interval);
        if (done) return;
        var mainFrame = false;
        try { mainFrame = !!win.frameElement && win.frameElement.name === 'frameEditor'; } catch(e) {}
        if (mainFrame) {
          console.error('[EO] #49 aspect patch: CPresentation not loaded after ' +
            (limitMs / 1000) + 's, not installed');
        }
      }, limitMs);
    }

    function _isPdfEditorFrame(win) {
      try {
        return win.location.pathname.indexOf('/pdfeditor/') !== -1;
      } catch(e) {
        return false;
      }
    }

    // Runs fn once the frame holds the live editor document, for up to 30 s.
    // about:blank has a head too, so the SDK being up is what tells them apart.
    function _whenEditorReady(win, fn) {
      var interval = setInterval(function() {
        try {
          if (!win.Asc || !win.Asc.editor) return;
          var head = win.document && win.document.head;
          if (!head) return;
          clearInterval(interval);
          fn(head);
        } catch(e) {
          clearInterval(interval);
        }
      }, 50);
      setTimeout(function() { clearInterval(interval); }, 30000);
    }

    function _isSpreadsheetEditorFrame(win) {
      try {
        return win.location.pathname.indexOf('/spreadsheeteditor/') !== -1;
      } catch(e) {
        return false;
      }
    }

    // Not named _isLinux: this file and bridge.js share one global scope, and a
    // function of that name replaced bridge.js's _isLinux flag with something
    // always true, so Save As on Windows and macOS offered a single format.
    function _isLinuxFrame(win) {
      return !!win.navigator.platform && win.navigator.platform.indexOf('Linux') !== -1;
    }

    // The rows of the print panel (File > Print) that Linux has no use for:
    // the print dialog of the desktop is where the printer, the color, the
    // pages, the copies and the sides are picked, and what the panel sets for
    // them is not passed on. The panel keeps what lays out the document.
    function _linuxPrintPanelStyle(isSpreadsheet) {
      // A control and the label in the row above it.
      function labelled(id) {
        return ['tr:has(> td > ' + id + ')', 'tr:has(+ tr > td > ' + id + ')'];
      }
      var rows = [].concat(
        labelled('#print-combo-printer'),
        labelled('#print-combo-color-printing'),
        labelled('#print-combo-sides'),
        // The Print button opens the same dialog as this link.
        ['tr:has(> td > #print-btn-system-dialog)']
      );
      if (isSpreadsheet) {
        // "Print range" picks sheets here, which the dialog does not.
        rows.push('tr:has(> td > .pages > #print-spin-pages-from)');
        rows.push('tr:has(> td > .pages > #print-txt-copies)');
      } else {
        rows = rows.concat(labelled('#print-combo-range'));
        // Pages and Copies share a table of their own inside one row.
        rows.push('tr:has(> td > table #print-txt-copies)');
      }
      return rows.join(',\n') + ' { display: none !important; }';
    }

    // The Print buttons of the print panel start disabled and web-apps only
    // enables them once a printer is picked in the panel. Without a printer
    // they print through the print dialog of the desktop.
    function _enablePrintButtons(app) {
      var view = app.getController('Print').printSettings;
      var buttons = view.btnsPrint || [view.btnPrint];
      for (var i = 0; i < buttons.length; i++) {
        if (buttons[i]) buttons[i].setDisabled(false);
      }
    }

    // The print panel is one view, shown by the printer button of the title
    // bar and by File > Print. From the first time this finds the view, which
    // web-apps creates with its later scripts, the Print buttons are enabled
    // each time the panel is shown, whichever of the two opened it.
    function _enablePrintButtonsOnShow(app) {
      var view = app.getController('Print').printSettings;
      if (!view || view._eoEnablesPrint) return;
      view._eoEnablesPrint = true;
      var show = view.show;
      view.show = function() {
        var shown = show.apply(this, arguments);
        _enablePrintButtons(app);
        return shown;
      };
    }

    function _disableWindowsPrint(view) {
      var buttons = view.btnsPrint || [view.btnPrint];
      buttons.forEach(function(button) { if (button) button.setDisabled(true); });
    }

    function _clearWindowsPrinter(view) {
      if (view.cmbPrinter) {
        view.cmbPrinter.clearSelection();
        view.cmbPrinter.setRawValue('');
      }
      _disableWindowsPrint(view);
    }
    // The printer dropdown renders its own data-value attribute. Escape only
    // the template copy. The model must keep the exact Windows name for IPC.
    function _watchPrinterChoice(win, view) {
      var combo = view.cmbPrinter;
      if (!combo || combo._eoChoiceHook) return;
      combo._eoChoiceHook = true;
      if (combo.itemsTemplate) {
        var template = combo.itemsTemplate;
        combo.itemsTemplate = function(data) {
          var items = data.items.map(function(item) {
            var value = String(item.value).replace(/&/g, '&amp;').replace(/"/g, '&quot;')
              .replace(/</g, '&lt;').replace(/>/g, '&gt;');
            return Object.assign({}, item, { value: value });
          });
          return template.call(this, Object.assign({}, data, { items: items }));
        };
      }
      // web-apps passes the view when it selects the default itself and the
      // combo when the user clicks a row. Only the latter is a session choice.
      combo.on('selected', function(sender, record) {
        if (sender !== combo || !record || !record.value) return;
        win._eoChosenPrinter = record.value;
        if (view._eoPrinterRequest) _disableWindowsPrint(view);
      });
    }

    // web-apps merges incremental lists and keeps the selected model across
    // setData. Windows returns a complete snapshot, including an empty list.
    function _replaceWindowsPrinters(win, controller, view, queues) {
      var current = win._eoChosenPrinter || queues.current;
      var printers = queues.list;
      if (!printers.some(function(row) { return row.name === current; })) current = null;
      if (controller._state) {
        controller._state.currentPrinter = null;
        controller._state.printersList = [];
      }
      _clearWindowsPrinter(view);
      var config = { printers: printers, current_printer: current };
      if (typeof win.on_native_message === 'function') {
        win.on_native_message('printer:config', JSON.stringify(config));
      } else {
        controller.setPrintersInfo(current, printers, false);
      }
    }

    async function _refreshWindowsPrinters(win, controller, view) {
      var request = {};
      view._eoPrinterRequest = request;
      var queues = { current: null, list: [] };
      try {
        _watchPrinterChoice(win, view);
        _clearWindowsPrinter(view);
        var raw = await window.__TAURI__.core.invoke('list_printers');
        queues = window._eoWindowsPrinters(raw);
      } catch (err) {
        window._eoLog('[EO] Print: list_printers error: ' + err);
      }
      if (view._eoPrinterRequest !== request || controller.printSettings !== view) return;
      view._eoPrinterRequest = null;
      try {
        _replaceWindowsPrinters(win, controller, view, queues);
      } catch (err) {
        window._eoLog('[EO] Print: updating the printer list failed: ' + err);
      }
    }

    function _watchWindowsPrintPanel(win, app) {
      var controller = app.getController('Print');
      var view = controller && controller.printSettings;
      if (!view || view._eoPrinterHook || typeof view.show !== 'function') return;
      view._eoPrinterHook = true;
      var show = view.show;
      view.show = function() {
        var shown = show.apply(this, arguments);
        _refreshWindowsPrinters(win, controller, this);
        return shown;
      };
      // A title-bar request can create and show the view in one call.
      if (view.isVisible && view.isVisible()) _refreshWindowsPrinters(win, controller, view);
    }

    function injectBridgeDeep(win) {
      installPinchZoomGuard(win);
      try {
        var hasADE = false;
        try { hasADE = !!win.AscDesktopEditor; } catch(e) {}

        _installFrameDiagnostics(win);

        if (win && !hasADE) {
          try {
            win.NATIVE_EDITOR_ENJINE = undefined;
            win.IS_NATIVE_EDITOR = undefined;
            delete win['native'];
          } catch(e) {}

          var ade = {};
          for (var k in window.AscDesktopEditor) {
            ade[k] = window.AscDesktopEditor[k];
          }
          win.AscDesktopEditor = ade;
          win.RendererProcessVariable = window.RendererProcessVariable;
          win._eoLog = window._eoLog;

          // Patch fetch to merge incomplete locale files with en.json fallback
          if (!win._eoLocalePatchApplied) {
            win._eoLocalePatchApplied = true;
            var _origWinFetch = win.fetch;
            win.fetch = function(url, options) {
              if (typeof url === 'string' && /locale\/[a-z]([a-z-]*)?\.json$/i.test(url)) {
                var langMatch = url.match(/locale\/([a-z]([a-z-]*)?)\.json$/i);
                if (langMatch && langMatch[1] !== 'en') {
                  var enUrl = url.replace(/locale\/[a-z]([a-z-]*)?\.json$/i, 'locale/en.json');
                  return Promise.all([
                    _origWinFetch.call(win, enUrl, options).then(function(r) { return r.json(); }),
                    _origWinFetch.call(win, url, options).then(function(r) { return r.json(); })
                  ]).then(function(results) {
                    var merged = {};
                    var enKeys = Object.keys(results[0]);
                    var langKeys = Object.keys(results[1]);
                    for (var i = 0; i < enKeys.length; i++) merged[enKeys[i]] = results[0][enKeys[i]];
                    for (var i = 0; i < langKeys.length; i++) merged[langKeys[i]] = results[1][langKeys[i]];
                    return new Response(JSON.stringify(merged), {
                      status: 200,
                      headers: { 'Content-Type': 'application/json' }
                    });
                  });
                }
              }
              return _origWinFetch.call(win, url, options);
            };
          }

          // The format panels of Save As and Export (patches/web-apps/0013 and
          // 0014) list only the formats the bridge maps to an extension (_eoSaveAsFilters
          // in bridge.js): anything else silently saves in the document's
          // current format instead of the chosen one. A PDF is never the file
          // the window edits, so it is only in Export.
          if (!win._eoSaveAsPanelStyled) {
            var supportedFormats = [
              65, 67, 68, 69, 76,  // word: docx, odt, rtf, txt, dotx
              257, 259, 260, 262,  // cell: xlsx, ods, csv, xltx
              129, 131, 135,       // slide: pptx, odp, potx
              513                  // pdf (all editors)
            ];
            var formatFilter = '';
            var itemFilter = '';
            for (var fi = 0; fi < supportedFormats.length; fi++) {
              formatFilter += ':not([format="' + supportedFormats[fi] + '"])';
              itemFilter += ':not(:has(.btn-doc-format[format="' + supportedFormats[fi] + '"]))';
            }
            var pdfItem = ':has(.btn-doc-format[format="513"])';
            var saveAsStyleInterval = setInterval(function() {
              try {
                // about:blank has a head too, and a style put there is lost
                // when the frame navigates to the editor: wait for the SDK.
                if (!win.Asc || !win.Asc.editor) return;
                var head = win.document && win.document.head;
                if (!head) return;
                var style = win.document.createElement('style');
                style.textContent =
                  // The tile container carries no format attribute, so hiding
                  // only the inner button would leave empty cells in the grid.
                  // The child rule stays as the fallback if :has() ever fails.
                  '#panel-saveas .format-item' + itemFilter + ',\n' +
                  '#panel-savecopy .format-item' + itemFilter + ',\n' +
                  '#panel-saveas .format-item' + pdfItem + ' { display: none !important; }\n' +
                  '#panel-saveas .btn-doc-format' + formatFilter + ',\n' +
                  '#panel-savecopy .btn-doc-format' + formatFilter + ',\n' +
                  '#panel-saveas .btn-doc-format[format="513"] { display: none !important; }\n' +
                  // Focused by Ctrl+Shift+S (_eoShowSaveAsFormats).
                  '.btn-doc-format:focus-visible { outline: 2px solid var(--border-control-focus, #848484); }';
                head.appendChild(style);
                clearInterval(saveAsStyleInterval);
                win._eoSaveAsPanelStyled = true;
                win._eoLog('[EO] Save As and Export panel style installed');
              } catch(e) {
                clearInterval(saveAsStyleInterval);
              }
            }, 50);
            setTimeout(function() { clearInterval(saveAsStyleInterval); }, 30000);
          }

          // PDF documents run no scripts, and three form features of the PDF
          // editor are built on them: the date field, the image button field and
          // the placeholder text of a field. Their controls are hidden rather
          // than left to create fields that do not work.
          // The editor is only known once the frame has left about:blank.
          if (!win._eoPdfScriptFeaturesHidden) {
            _whenEditorReady(win, function(head) {
              if (!_isPdfEditorFrame(win)) return;
              var style = win.document.createElement('style');
              style.textContent =
                '#slot-btn-form-datetime, #slot-btn-form-image { display: none !important; }\n' +
                'tr.form-text-combo:has(#form-txt-pholder) { display: none !important; }';
              head.appendChild(style);
              win._eoPdfScriptFeaturesHidden = true;
              win._eoLog('[EO] PDF form controls hidden');
            });
          }

          if (!win._eoPrintPanelStyled && _isLinuxFrame(win)) {
            _whenEditorReady(win, function(head) {
              var style = win.document.createElement('style');
              style.textContent = _linuxPrintPanelStyle(_isSpreadsheetEditorFrame(win));
              head.appendChild(style);
              win._eoPrintPanelStyled = true;
              win._eoLog('[EO] Print panel: rows of the system print dialog hidden');
            });
          }

          // Language pickers (#6): web-apps renders the spellcheck indicator as
          // an <svg> that it only fills with a <use> when the language has a
          // dictionary. The size comes from ".icon.spellcheck-lang", a class the
          // same template only adds in that case, so an indicator for a language
          // without a dictionary is an svg with no CSS size at all and falls back
          // to the SVG default of 300x150. Measured in this build: every entry of
          // the status bar menu (252 of 252, no dictionaries are bundled) blew up
          // from 42px to 180px tall and the menu from 462px to 762px wide, which
          // is the wrecked dropdown of the report.
          //
          // Hiding only the EMPTY indicators is deliberate: it is equivalent to
          // dropping the whole icon column while no dictionary ships, and it
          // keeps the indicator for the languages that would have one if
          // dictionaries are ever bundled.
          //
          // The combo of the "Select document language" dialog needs its own
          // rule: its input indicator always carries the <use> and web-apps
          // toggles the "spellcheck-lang" class on it instead (LanguageDialog's
          // onLangSelect), so it becomes the same unsized 300x150 svg, absolutely
          // positioned over the dialog. Both rules are keyed on classes that only
          // the language pickers use, so they are inert in the editors that have
          // no language dialog.
          if (!win._eoLangPickerStyled) {
            var langStyleInterval = setInterval(function() {
              try {
                // about:blank has a head too, and a style put there is lost
                // when the frame navigates to the editor: wait for the SDK.
                if (!win.Asc || !win.Asc.editor) return;
                var head = win.document && win.document.head;
                if (!head) return;
                var langStyle = win.document.createElement('style');
                langStyle.textContent =
                  // ".lang-menu" also covers the table language submenu of the
                  // context menu, which renders an <i> instead of an <svg>: that
                  // one measures 0x0 empty, so the rule is a no-op there.
                  '.lang-menu .icon:not(.spellcheck-lang):not(:has(use)),\n' +
                  '.combo-langs .dropdown-menu .icon:not(.spellcheck-lang):not(:has(use)),\n' +
                  '.combo-langs .input-icon:not(.spellcheck-lang) { display: none !important; }';
                head.appendChild(langStyle);
                clearInterval(langStyleInterval);
                win._eoLangPickerStyled = true;
                win._eoLog('[EO] Language picker style installed');
              } catch(e) {
                clearInterval(langStyleInterval);
              }
            }, 50);
            setTimeout(function() { clearInterval(langStyleInterval); }, 30000);
          }

          // Export writes a copy in the format picked in its panel, which
          // web-apps calls "Save Copy as" (patches/web-apps/0014): the entry and
          // the panel's header take the app's word for it, as LibreOffice uses.
          // The panel of Save As is headed "Download as", an online word: it
          // takes the caption of its entry. Two things make a single pass
          // insufficient: this runs before the frame has navigated to the
          // editor document (so the timer waits for the live document rather
          // than patching the one being replaced), and web-apps rewrites the
          // captions every time it renders the File menu (so the observer stays
          // connected for the life of the document instead of firing once).
          if (!win._eoExportCaptionPatched && win.MutationObserver) {
            win._eoExportCaptionPatched = true;
            var exportLabel = window._t ? window._t('export') : 'Export';
            var captionOf = function(entry) {
              var link = entry && entry.querySelector('a');
              if (!link) return null;
              // The anchor is an icon span followed by a bare text node.
              for (var ni = link.childNodes.length - 1; ni >= 0; ni--) {
                var node = link.childNodes[ni];
                if (node.nodeType === 3 && node.nodeValue.trim()) return node;
              }
              return null;
            };
            var renameExportEntry = function() {
              var caption = captionOf(win.document.getElementById('fm-btn-save-copy'));
              // The guard also stops the observer from waking itself up.
              if (caption && caption.nodeValue !== exportLabel) caption.nodeValue = exportLabel;
            };
            var setPanelHeader = function(panelId, label) {
              var panel = win.document.getElementById(panelId);
              var header = panel && panel.querySelector('.header');
              if (header && label && header.textContent !== label) header.textContent = label;
            };
            var renameHeaders = function() {
              var saveAsCaption = captionOf(win.document.getElementById('fm-btn-download'));
              setPanelHeader('panel-saveas', saveAsCaption && saveAsCaption.nodeValue.trim());
              setPanelHeader('panel-savecopy', exportLabel);
            };
            var exportCaptionInterval = setInterval(function() {
              try {
                // about:blank has a body too, so the SDK being up is what tells
                // the live editor document apart from the one it replaces.
                if (!win.Asc || !win.Asc.editor || !win.document || !win.document.body) return;
                clearInterval(exportCaptionInterval);
                var exportObserver = new win.MutationObserver(function() {
                  renameExportEntry();
                  renameHeaders();
                });
                exportObserver.observe(win.document.documentElement,
                  { childList: true, subtree: true, characterData: true });
                renameExportEntry();
                renameHeaders();
                win._eoLog('[EO] Export caption watcher installed');
                _installMenuShortcuts(win);
              } catch(e) {
                clearInterval(exportCaptionInterval);
              }
            }, 50);
            setTimeout(function() { clearInterval(exportCaptionInterval); }, 30000);
          }

          // "Remove note separator" (#42): a File menu entry of the Word editor
          // only, since the surgery is on word/footnotes.xml of a .docx. Same
          // shape as the Export caption watcher above and for the same two
          // reasons: this runs before the frame has navigated to the editor
          // document, and web-apps re-renders the File menu, which drops
          // anything it did not put there itself.
          if (!win._eoNoteSeparatorEntryInstalled && win.MutationObserver &&
              window.AscDesktopEditor._currentDocType === 'word') {
            win._eoNoteSeparatorEntryInstalled = true;
            var noteSepId = 'fm-btn-eo-note-separator';
            var noteSepLabel = window._t ? window._t('removeNoteSeparator') : 'Note lines';
            var addNoteSeparatorEntry = function() {
              var doc = win.document;
              // Also what stops the observer from waking itself up on the entry
              // it just inserted.
              if (doc.getElementById(noteSepId)) return;
              // Cloned from an entry web-apps rendered itself, so the item picks
              // up whatever classes and inner markup this build gives them
              // rather than a copy that ages badly.
              // Save As ("fm-btn-save-desktop") first: it is the one File menu
              // entry web-apps renders with no icon, so its markup is already
              // the shape this entry needs. Print/Save are the fallback if the
              // build did not render it.
              var template = doc.getElementById('fm-btn-save-desktop') ||
                doc.getElementById('fm-btn-print') ||
                doc.getElementById('fm-btn-save');
              if (!template || !template.querySelector('a')) return;

              var entry = template.cloneNode(true);
              entry.id = noteSepId;
              // Layout names, hints and the scaling hook belong to the entry
              // this was cloned from.
              entry.removeAttribute('data-layout-name');
              entry.removeAttribute('ratio');
              entry.style.display = 'list-item';
              var link = entry.querySelector('a');
              link.removeAttribute('data-hint-title');
              link.removeAttribute('data-eo-key');
              link.removeAttribute('aria-keyshortcuts');
              link.removeAttribute('id');
              // The label is indented the way the iconless entries are: the
              // stylesheet gives ".fm-btn > a[data-no-icon]" the same left
              // padding that an icon box plus its margin occupies, and that is
              // exactly how web-apps aligns Save As. Keeping a stripped icon
              // node instead loses the "menu-item-icon" class that carries the
              // width and the 8px margin, so the label started flush against
              // the padding while every neighbour started 28px in - which is
              // what made this entry read as centred next to the others.
              var icons = link.querySelectorAll('.menu-item-icon');
              for (var ii = 0; ii < icons.length; ii++) {
                icons[ii].parentNode.removeChild(icons[ii]);
              }
              link.setAttribute('data-no-icon', '');
              for (var ni = link.childNodes.length - 1; ni >= 0; ni--) {
                if (link.childNodes[ni].nodeType === 3) link.removeChild(link.childNodes[ni]);
              }
              link.appendChild(doc.createTextNode(noteSepLabel));

              // The clone carries no handler of its own (cloneNode copies markup,
              // not listeners) and web-apps has no MenuItem registered for it, so
              // the click is stopped here rather than left to a delegated handler
              // that would look this entry up and find nothing.
              entry.addEventListener('click', function(e) {
                e.preventDefault();
                e.stopPropagation();
                if (window._eoRemoveNoteSeparator) window._eoRemoveNoteSeparator();
              }, true);

              template.parentNode.insertBefore(entry, template.nextSibling);
            };
            var noteSepInterval = setInterval(function() {
              try {
                // about:blank has a body too, so the SDK being up is what tells
                // the live editor document apart from the one it replaces.
                if (!win.Asc || !win.Asc.editor || !win.document || !win.document.body) return;
                clearInterval(noteSepInterval);
                var noteSepObserver = new win.MutationObserver(function() {
                  addNoteSeparatorEntry();
                });
                noteSepObserver.observe(win.document.documentElement,
                  { childList: true, subtree: true });
                addNoteSeparatorEntry();
                win._eoLog('[EO] Note separator entry watcher installed');
              } catch(e) {
                clearInterval(noteSepInterval);
              }
            }, 50);
            setTimeout(function() { clearInterval(noteSepInterval); }, 30000);
          }

          // Aspect-locked objects on a slide size change (#49), see
          // _eoMakeAspectResize. CPresentation lives in sdk-all.js, which sdkjs
          // loads asynchronously, hence the wait.
          if (!win._eoAspectPatchStarted &&
              window.AscDesktopEditor._currentDocType === 'slide') {
            win._eoAspectPatchStarted = true;
            _watchAspectResize(win, 120000);
          }

          window._patchButtonHint(win);

          var saveAsPatched = false;
          var savePatchInterval = setInterval(function() {
            try {
              if (!saveAsPatched && win.Asc && win.Asc.editor) {
                var api = win.Asc.editor;

                // Euro Office is a local desktop application even though Tauri
                // serves its assets through a custom http(s) protocol. Production
                // Web Apps can otherwise snapshot the base SDK's protocol check
                // before the desktop override and expose the online "Download as"
                // flow. Keep the API authoritative for all later mode checks.
                var reportedOffline = 'unavailable';
                try { reportedOffline = String(api.asc_isOffline()); } catch(e) {}
                api.asc_isOffline = api['asc_isOffline'] = function() { return true; };
                win._eoLog('[EO] desktop-offline API override: reported=' + reportedOffline);

                var origDownloadAs = api.asc_DownloadAs;
                api.asc_DownloadAs = api['asc_DownloadAs'] = function(options) {
                  if (options && options.isNaturalDownload) {
                    return origDownloadAs.call(api, options);
                  }

                  // The TXT/CSV export flows put their encoding settings in
                  // options.advancedOptions, but the desktop save path in sdkjs
                  // assumes that field is always the print options object and
                  // calls asc_getNativeOptions() on it. The resulting TypeError
                  // fires after sync_StartAction, so isLongAction() stays true
                  // and every later save (Ctrl+S included) becomes a silent
                  // no-op until restart. Drop anything that is not the print
                  // object; the bridge ignores those settings anyway.
                  if (options && options.advancedOptions &&
                      typeof options.advancedOptions.asc_getNativeOptions !== 'function') {
                    options.advancedOptions = undefined;
                  }

                  // Export (the panel web-apps calls Save Copy as) marks its
                  // options isSaveAs; Save As does not.
                  if (options && options.isSaveAs) {
                    window._eoRequestExport(function() { saveInDesktop(options); });
                    return;
                  }
                  saveInDesktop(options);
                };

                var saveInDesktop = function(options) {
                  var docType = win.AscDesktopEditor._currentDocType || '';

                  // Cell and Slide gate asc_Save behind canSave. A Save As/export must
                  // still work for an unmodified document, so enter the desktop save
                  // bridge directly, preserving the PDF print options.
                  if ((docType === 'cell' || docType === 'slide') &&
                      typeof win.DesktopOfflineAppDocumentStartSave === 'function') {
                    if (docType === 'cell' && typeof api.asc_closeCellEditor === 'function') {
                      api.asc_closeCellEditor();
                    }
                    if (!editorCanSave()) return;
                    if (docType === 'slide') sendChangesToRecovery();
                    keepSavedIndexForEndSave(api);
                    saveCurrentPoint();
                    win.DesktopOfflineAppDocumentStartSave(true, undefined, undefined, undefined, options);
                    return;
                  }

                  // Save As and Export by hand are refused in a review view;
                  // the user is told how to go on.
                  if (!api.__eoEditingError && reviewViewDocument()) {
                    tellSaveRefusedInReviewView();
                    return;
                  }
                  // After an editor error the bridge leaves a review view; a
                  // Save As it has not got to yet writes the document under it.
                  // One that cannot leave it writes nothing: never the view.
                  if (api.__eoEditingError && !leaveReviewView()) {
                    tellReviewViewNotLeft();
                    return;
                  }
                  api.asc_Save(false, true, undefined, options);
                };

                var tellSaveRefusedInReviewView = function() {
                  if (typeof window._eoTellSaveRefusedInReviewView !== 'function') return;
                  window._eoTellSaveRefusedInReviewView();
                };

                var tellReviewViewNotLeft = function() {
                  if (typeof window._eoTellReviewViewNotLeft !== 'function') return;
                  window._eoTellReviewViewNotLeft();
                };

                // The Final and Original views of a document show a point of
                // their own, undone when the view is left, that no save takes.
                var reviewViewDocument = function() {
                  var logicDocument = api.WordControl && api.WordControl.m_oLogicDocument;
                  if (!logicDocument || typeof logicDocument.IsViewModeInReview !== 'function') return null;
                  if (!logicDocument.IsViewModeInReview()) return null;
                  return logicDocument;
                };

                // Answers whether the document is out of the view, as
                // _eoLeaveReviewView of the bridge, with the same mark.
                var leaveReviewView = function() {
                  var logicDocument = reviewViewDocument();
                  if (!logicDocument) return !api.__eoReviewViewNotLeft;
                  try {
                    logicDocument.SetDisplayModeInReview(win.Asc['c_oAscDisplayModeInReview']['Edit'], true);
                  } catch(e) {
                    if (typeof window._eoLog === 'function') window._eoLog('[SAVE] leaving the review view failed: ' + ((e && e.message) || e));
                    api.__eoReviewViewNotLeft = true;
                    return false;
                  }
                  if (!reviewViewDocument()) return true;
                  api.__eoReviewViewNotLeft = true;
                  return false;
                };

                // What asc_Save asks before it saves, and refuses a Ctrl+S by:
                // no save, long action, group of actions or transaction of
                // History under way. A Save As begun in one would write an
                // edit half made and mark its open point as the saved one:
                // the finished edit then shows a document with no changes.
                var editorCanSave = function() {
                  if (api.canSave !== true) return false;
                  return api._saveLocalCheck();
                };

                // What asc_Save keeps before a save: a save that ends with any
                // code but 0 (an export, a cancelled Save As) puts it back as
                // the saved point. Without it that point became undefined, and
                // a document with no changes showed as modified.
                var keepSavedIndexForEndSave = function(api) {
                  var history = win.AscCommon && win.AscCommon.History;
                  if (!history) return;
                  api.LastUserSavedIndex = history.UserSavedIndex;
                };

                // What asc_Save does first, with the call the autosave makes:
                // the recovery session gets the changes it has not been sent.
                // The autosave of the presentation editor skips a document
                // with no changes, which this one is once the save has ended.
                // The one of the spreadsheet editor sends them all the same.
                var sendChangesToRecovery = function() {
                  var history = win.AscCommon && win.AscCommon.History;
                  if (!history || typeof history.Have_Changes !== 'function') return;
                  if (history.Have_Changes(true) !== true) return;
                  api.asc_Save(true);
                };

                // What asc_Save does next: the point being written is the
                // saved one, and stays so when the save ends with 0. Without
                // it a Save As left the saved point on the file before, and
                // an undo back to it showed a document with no changes.
                // SavedIndex stays: it is what the recovery session has.
                var saveCurrentPoint = function() {
                  var history = win.AscCommon && win.AscCommon.History;
                  if (!history) return;
                  history.UserSavedIndex = history.Index;
                  history.ForceSave = false;
                };

                if (typeof win.DesktopOfflineAppDocumentStartSave !== 'function') {
                  win.DesktopOfflineAppDocumentStartSave = win['DesktopOfflineAppDocumentStartSave'] = function(isSaveAs) {
                    var _param = isSaveAs ? 'saveas=true;' : '';
                    win.AscDesktopEditor.LocalFileSave(_param, api.currentPassword || '', undefined, 0,
                      JSON.stringify(api['getAdditionalSaveParams'] ? api['getAdditionalSaveParams']() : {}));
                  };
                }

                win.document.addEventListener('keydown', function(e) {
                  // With Cmd held, WebKit on macOS reports the letter unshifted ('s').
                  if ((e.ctrlKey || e.metaKey) && e.shiftKey && String(e.key).toLowerCase() === 's') {
                    e.preventDefault();
                    e.stopPropagation();
                    if (!_showSaveAsFormats(win)) api.asc_DownloadAs();
                  }
                  if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key === 'o') {
                    e.preventDefault();
                    e.stopPropagation();
                    window.AscDesktopEditor.LocalFileOpen();
                  }
                  window._eoNewDocumentShortcut(e);
                  window._eoPrintShortcut(e, win);
                }, true);

                saveAsPatched = true;
                clearInterval(savePatchInterval);
              }
            } catch(e) {
              clearInterval(savePatchInterval);
            }
          }, 50);
          setTimeout(function() { clearInterval(savePatchInterval); }, 30000);

          // The production Web Apps bundle computes File-menu visibility once
          // while it initializes. Reassert desktop/offline mode on the controller
          // state as well as the SDK API, then ask the menu to reapply that state.
          // This keeps the local "Save as" and PDF export actions gated by
          // canDownload. It also hides the "Download as" entry, which the style
          // installed above brings back on purpose as the format picker.
          var desktopModePatched = false;
          var desktopModeLastError = '';
          var desktopModeInterval = setInterval(function() {
            if (desktopModePatched) return;
            try {
              var editorApps = [
                { name: 'word', app: win.DE },
                { name: 'cell', app: win.SSE },
                { name: 'slide', app: win.PE }
              ];
              for (var ei = 0; ei < editorApps.length; ei++) {
                var editorApp = editorApps[ei];
                if (!editorApp.app || !editorApp.app.getController) continue;

                var mainController = editorApp.app.getController('Main');
                var leftMenuController = editorApp.app.getController('LeftMenu');
                if (!mainController || !mainController.appOptions ||
                    !leftMenuController || !leftMenuController.mode) continue;

                var previousDesktop = mainController.appOptions.isDesktopApp;
                var previousOffline = mainController.appOptions.isOffline;
                mainController.appOptions.isDesktopApp = true;
                mainController.appOptions.isOffline = true;
                leftMenuController.mode.isDesktopApp = true;
                leftMenuController.mode.isOffline = true;

                if (typeof leftMenuController.setMode === 'function') {
                  leftMenuController.setMode(leftMenuController.mode);
                }

                win._eoLog('[EO] desktop-offline UI mode: editor=' + editorApp.name +
                  ' previousDesktop=' + previousDesktop +
                  ' previousOffline=' + previousOffline +
                  ' canDownload=' + leftMenuController.mode.canDownload);
                desktopModePatched = true;
                clearInterval(desktopModeInterval);
                break;
              }
            } catch(e) {
              var modeError = String(e.message || e);
              if (modeError !== desktopModeLastError) {
                desktopModeLastError = modeError;
                win._eoLog('[EO] desktop-offline UI mode retry: ' + modeError);
              }
            }
          }, 50);
          setTimeout(function() {
            clearInterval(desktopModeInterval);
            if (!desktopModePatched) {
              win._eoLog('[EO] desktop-offline UI mode was not applied before timeout');
            }
          }, 30000);

          // Supply printer list to print preview panel
          var printSetupDone = false;
          var printSetupInterval = setInterval(function() {
            if (printSetupDone) return;
            try {
              var apps = [win.DE, win.SSE, win.PE, win.PDFE];
              for (var ai = 0; ai < apps.length; ai++) {
                var app = apps[ai];
                if (!app || !app.getController) continue;
                try {
                  var lm = app.getController('LeftMenu');
                  if (lm && lm.mode && lm.leftMenu && lm.leftMenu.showMenu) {
                    var origShowMenu = lm.leftMenu.showMenu;
                    var printApp = app;
                    var isWindows = navigator.platform && navigator.platform.indexOf('Win') !== -1;
                    if (isWindows) _watchWindowsPrintPanel(win, printApp);
                    lm.leftMenu.showMenu = function(tag) {
                      var shown = origShowMenu.apply(this, arguments);
                      try {
                        if (isWindows) {
                          _watchWindowsPrintPanel(win, printApp);
                        } else if (_isLinuxFrame(win)) {
                          _enablePrintButtonsOnShow(printApp);
                          if (tag === 'file:printpreview') _enablePrintButtons(printApp);
                        }
                      } catch(be) {
                        window._eoLog('[EO] Print: the print panel could not be updated: ' + be);
                      }
                      return shown;
                    };
                    printSetupDone = true;
                    clearInterval(printSetupInterval);
                    return;
                  }
                } catch(e2) {}
              }
            } catch(e) {}
          }, 200);
          setTimeout(function() { clearInterval(printSetupInterval); }, 30000);

          var fontPatched = false;
          var fontsPreloaded = false;
          var fontPatchInterval = setInterval(function() {
            try {
              _applySystemFontsToFrame(win);
              _installFontThumbnailFallback(win);
              if (win.AscFonts && win.AscFonts.CFontFileLoader) {
                if (!fontPatched) {
                  _patchLoadFontAsync(win);
                  fontPatched = true;
                }
                if (!fontsPreloaded && win.AscFonts.g_font_files && win.AscFonts.g_font_files.length > 0) {
                  // Preloading the bundled 16 files is cheap; preloading hundreds
                  // of system fonts synchronously would freeze startup and waste RAM.
                  if (!win._eoSystemFontsInjected) _preloadAllFonts(win);
                  fontsPreloaded = true;
                }
                if (win.AscFonts.g_fontApplication && win.AscFonts.g_fontApplication.g_fontSelections) {
                  _injectFontSelections(win);
                }
              }
            } catch(e) {
              clearInterval(fontPatchInterval);
            }
          }, 5);
          setTimeout(function() { clearInterval(fontPatchInterval); }, 30000);

          // ── TABS FIX: strip Tauri dev-server HTML wrapper from templates ──
          // Tauri dev server wraps served files in <html><head><script>...
          // This corrupts RequireJS text! plugin loads (.template files).
          // Fix: patch _.template to strip the wrapper before compiling.
          var _tabsTemplatePatched = false;
          var tabsTemplateInterval = setInterval(function() {
            if (_tabsTemplatePatched) return;
            try {
              if (!win._ || !win._.template) return;

              var origTemplate = win._.template;
              var headEndTag = '<' + '/head>';
              var htmlEndTag = '<' + '/html>';
              var bodyOpenRe = new RegExp('^\\s*<body[^>]*>\\s*', 'i');
              var bodyCloseRe = new RegExp('\\s*<' + '/body>\\s*$', 'i');

              win._.template = function(text, settings, oldSettings) {
                if (typeof text === 'string' && text.indexOf(headEndTag) !== -1 && text.substring(0, 5) === '<html') {
                  var headEnd = text.indexOf(headEndTag);
                  if (headEnd !== -1) {
                    var stripped = text.substring(headEnd + headEndTag.length);
                    var htmlEnd = stripped.lastIndexOf(htmlEndTag);
                    if (htmlEnd !== -1) {
                      stripped = stripped.substring(0, htmlEnd);
                    }
                    stripped = stripped.replace(bodyOpenRe, '').replace(bodyCloseRe, '');
                    if (stripped.indexOf('&lt;%') !== -1 || stripped.indexOf('%&gt;') !== -1) {
                      stripped = stripped
                        .replace(/&lt;%/g, '<%')
                        .replace(/%&gt;/g, '%>');
                    }
                    text = stripped;
                  }
                }
                return origTemplate.call(this, text, settings, oldSettings);
              };

              _tabsTemplatePatched = true;
              clearInterval(tabsTemplateInterval);
            } catch(e) {}
          }, 5);
          setTimeout(function() { clearInterval(tabsTemplateInterval); }, 30000);
          // ── END TABS FIX ──────────────────────────────────────────────
        }

        _installSdkPhaseMarks(win);
      } catch(e) {
        _log('[INJECT] ERROR:', e.message);
      }
    }

    // Patch createElement to intercept iframe creation and inject bridge early
    var origCreateElement = document.createElement.bind(document);
    document.createElement = function(tag) {
      var el = origCreateElement(tag);
      if (tag.toLowerCase() === 'iframe') {
        var origSrcDescriptor = Object.getOwnPropertyDescriptor(HTMLIFrameElement.prototype, 'src');
        var origSrc = origSrcDescriptor.set;
        var patched = false;

        el.addEventListener('load', function() {
          injectBridgeDeep(el.contentWindow);
          // Also watch for nested iframes
          if (el.contentDocument) {
            var innerObserver = new MutationObserver(function(mutations) {
              mutations.forEach(function(m) {
                m.addedNodes.forEach(function(node) {
                  if (node.tagName === 'IFRAME') {
                    node.addEventListener('load', function() {
                      injectBridgeDeep(node.contentWindow);
                    });
                  }
                });
              });
            });
            innerObserver.observe(el.contentDocument, { childList: true, subtree: true });
          }
        });

        // Inject as soon as contentWindow becomes available
        var checkInterval = setInterval(function() {
          try {
            if (el.contentWindow) {
              injectBridgeDeep(el.contentWindow);
            }
            if (el.contentDocument && el.contentDocument.readyState === 'complete') {
              clearInterval(checkInterval);
            }
          } catch(e) {
            clearInterval(checkInterval);
          }
        }, 10);

        setTimeout(function() { clearInterval(checkInterval); }, 30000);
      }
      return el;
    };

    // Guard the outer document too, so pinch over the start screen (before any
    // editor iframe exists) cannot zoom the shell.
    installPinchZoomGuard(window);

    // Save As begins in the panel of formats (patches/web-apps/0013) with
    // the format the document would be saved in focused, so Enter picks it.
    // False where there is no such panel: the PDF editor saves through
    // asc_DownloadAs.
    function _showSaveAsFormats(win) {
      var leftMenu = _leftMenuOf(win);
      if (!leftMenu) return false;
      leftMenu.showMenu('file:saveas');
      _focusProposedFormat(win);
      return true;
    }

    function _leftMenuOf(win) {
      var apps = [win.DE, win.SSE, win.PE];
      for (var i = 0; i < apps.length; i++) {
        var app = apps[i];
        if (!app || !app.getController) continue;
        var controller = app.getController('LeftMenu');
        if (controller && controller.leftMenu) return controller.leftMenu;
      }
      return null;
    }

    async function _focusProposedFormat(win) {
      var format = await window._eoProposedSaveFormat();
      var panel = win.document.getElementById('panel-saveas');
      if (!panel) return;
      _letKeysPickFormats(panel);
      var tile = panel.querySelector('.btn-doc-format[format="' + format + '"]');
      if (tile) tile.focus();
    }

    // The tiles are plain elements: each one gets into the tab order, and
    // Enter or Space on it does what a click does.
    function _letKeysPickFormats(panel) {
      var tiles = panel.querySelectorAll('.btn-doc-format');
      for (var i = 0; i < tiles.length; i++) tiles[i].tabIndex = 0;
      if (panel._eoKeysPickFormats) return;
      panel._eoKeysPickFormats = true;
      panel.addEventListener('keydown', function(e) {
        if (e.key !== 'Enter' && e.key !== ' ') return;
        var tile = e.target && e.target.closest && e.target.closest('.btn-doc-format');
        if (!tile) return;
        e.preventDefault();
        e.stopPropagation();
        tile.click();
      });
    }

    function _fileTypeFor(docType) {
      if (docType === 'cell') return 'xlsx';
      if (docType === 'slide') return 'pptx';
      if (docType === 'pdf') return 'pdf';
      return 'docx';
    }

    // web-apps shows File > New and Create from template with a createUrl, and
    // only this one turns them, and Ctrl+N on Windows and macOS, into
    // execCommand('create:new') (Desktop.js). The PDF editor gets none.
    function _createUrlFor(docType) {
      if (docType === 'word' || docType === 'cell' || docType === 'slide') return 'desktop://create.new';
      return undefined;
    }

    window._openEditor = openEditor;
    window._eoOpenPath = _openPath;
    // `awaited`, when given, is the document the backend is still converting
    // (bridge.js, _eoAwaitDocument): the editor is created without waiting
    // for it, behind the page and its opening indicator until it arrives.
    async function openEditor(docType, awaited) {
      // The font cache may still be building (fonts_state.rs): sdkjs reads
      // AllFonts.js once, so the editor waits for the final one. Then fetch it
      // before the iframe is created so injection does not race LoadDocumentFonts.
      await window._eoWaitForFonts();
      await _prepareSystemFonts();
      await _prepareBundledFonts();
      // The conversion failed meanwhile: no editor for a document that is not coming.
      if (awaited && awaited.state === 'failed') return;
      window._eoOpenPhases.mark('fonts');
      delete window.AscDesktopEditor.blankLanguage;
      if (!awaited && !window._pendingFileData) {
        try {
          var language = _eoBlankLanguage(docType);
          var b64 = await window.__TAURI__.core.invoke('create_new', { docType: docType, language: language });
          if (!b64) throw new Error('Missing blank document');
          var defaultName = docType === 'cell' ? _t('newSpreadsheet') : docType === 'slide' ? _t('newPresentation') : _t('newDocument');
          // The blank it started from, in the format of Settings.
          var ext = await window.__TAURI__.core.invoke('unsaved_document_extension');
          if (docType === 'cell') window.AscDesktopEditor.blankLanguage = language;
          window._pendingFileData = {
            data: b64, path: null, name: defaultName, sourceName: ext ? 'blank.' + ext : null
          };
        } catch(e) {
          window._eoLog('[EO] create_new failed: ' + (e && e.message || e));
          window._eoOpenPhases.end();
          window._eoHideOpening();
          return _eoShowOpenFailure('createFailedMsg');
        }
      }
      window.AscDesktopEditor._currentDocType = docType;
      window._eoCloseSettings(false);
      document.getElementById('placeholder').classList.add('active');
      if (awaited && awaited.state === 'converting') {
        window._eoSetEditorBehind(true);
      } else {
        startScreen.classList.add('hidden');
        window._eoHideOpening();
      }
      if (awaited) awaited.editorCreated = true;
      var pendingName = window._pendingFileData && window._pendingFileData.name;

      new DocsAPI.DocEditor('placeholder', {
        type: 'desktop',
        width: '100%',
        height: '100%',
        documentType: docType,
        document: {
          title: (awaited && awaited.name) || pendingName || _t('newDocument'),
          url: '_offline_',
          fileType: _fileTypeFor(docType),
          // Known up front, so the PDF editor starts without asking the page.
          isForm: docType === 'pdf' ? false : undefined,
          key: 'local-' + Date.now(),
          permissions: {
            edit: true,
            download: true,
            print: true
          }
        },
        editorConfig: {
          mode: 'edit',
          lang: window._eoCurrentLang || 'en',
          targetApp: 'desktop',
          createUrl: _createUrlFor(docType),
          user: {
            id: 'local-user',
            name: _t('user')
          },
          customization: {
            about: false,
            feedback: false,
            // Document macros never run and the editor shows no macro prompt or Macros button.
            macros: false
          }
        },
        events: {
          onAppReady: function() {
            window._eoOpenPhases.mark('app_ready');
            var allFrames = document.querySelectorAll('iframe');
            _log('[EO] App ready: docType=' + docType + ' frames=' + allFrames.length);
            for (var fi = 0; fi < allFrames.length; fi++) {
              try {
                var fw = allFrames[fi].contentWindow;
                if (!fw || !fw.AscFonts || !fw.AscFonts.CFontFileLoader) continue;
                _patchLoadFontAsync(fw);
                if (!fw._eoSystemFontsInjected) _preloadAllFonts(fw);
                _injectFontSelections(fw);
              } catch(e) {}
            }
            _loadSystemFonts();
          },
          onDocumentReady: function() {
            window._eoOpenPhases.mark('document_ready');
            window._eoOpenPhases.end();
            _log('[EO] Document ready: docType=' + docType);
          },
          onError: function(event) {
            _log('[EO] Editor error event: docType=' + docType,
              event && event.data ? event.data : { message: 'missing event data' });
          },
          onWarning: function(event) {
            _log('[EO] Editor warning event: docType=' + docType,
              event && event.data ? event.data : { message: 'missing event data' });
          }
        }
      });
      window._eoOpenPhases.mark('iframe');
    }

    document.addEventListener('keydown', function(e) {
      // With Cmd held, WebKit on macOS reports the letter unshifted ('s').
      if ((e.ctrlKey || e.metaKey) && e.shiftKey && String(e.key).toLowerCase() === 's') {
        e.preventDefault();
        e.stopPropagation();
        var ref = _findEditorWindow(window);
        if (ref && _showSaveAsFormats(ref)) return;
        if (ref && ref.Asc && ref.Asc.editor) {
          ref.Asc.editor.asc_DownloadAs();
        } else {
          window.AscDesktopEditor.LocalFileSave('saveas=true;', '', undefined, 0, '{}');
        }
      }
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key === 'o') {
        e.preventDefault();
        e.stopPropagation();
        window.AscDesktopEditor.LocalFileOpen();
      }
      window._eoPrintShortcut(e);
      window._eoNewDocumentShortcut(e);
    }, true);

    // A blank document in this window: the start screen's buttons, and a
    // window started by File > New in another one (bridge.js).
    function newBlankHere(docType) {
      window._eoShowOpening(_t('creatingDocument'));
      openEditor(docType);
    }
    window._eoNewBlankHere = newBlankHere;

    document.querySelectorAll('.btn[data-type]').forEach(function(btn) {
      btn.addEventListener('click', function() {
        newBlankHere(btn.dataset.type);
      });
    });

    // As Ctrl+O: LocalFileOpen shows the dialog and keeps the chosen file from
    // starting a second open in this window.
    document.querySelector('.btn[data-open]').addEventListener('click', function() {
      if (!window.AscDesktopEditor) return;
      window.AscDesktopEditor.LocalFileOpen();
    });

    document.querySelector('.btn[data-new-markdown]').addEventListener('click', function() {
      window._eoNewMarkdown();
    });

    document.querySelector('.btn[data-edit-pdf]').addEventListener('click', function() {
      if (!window.AscDesktopEditor) return;
      window._eoEditPdf();
    });

    document.querySelector('.btn[data-new-from-template]').addEventListener('click', function() {
      if (!window.AscDesktopEditor) return;
      window._eoNewFromTemplate();
    });

    // Every opening goes through open_file or open_pdf, which is where the Rust
    // side records the recent files entry. `file` is { token, name } from the backend.
    // Returns false when the open failed and the caller may still explain why.
    async function _openPath(file, silent) {
      // Markdown has its own page (bridge.js, _eoOpenMarkdown).
      if (window._eoIsMarkdownPath(file.name)) {
        window._eoOpenMarkdown(file);
        return true;
      }
      var openId = window._eoOpenPhases.begin();
      window._eoShowOpening(window._eoOpeningFileText(file.name));
      try {
        await window._eoOpenWithEditor(file, openId);
        return true;
      } catch(e) {
        window._eoOpenPhases.end();
        // Without a dialog the app just drops back to the start screen and the
        // reason only reaches the log: the user cannot tell a damaged file from
        // a broken app (Issue #38).
        window._eoLog('[EO] Error opening file:', e);
        window._eoHideOpening();
        // Not a damaged file, whoever called: the caller has nothing to add.
        if (window._eoIsOpenElsewhere(e)) {
          await window._eoShowOpenError(e);
          return true;
        }
        if (!silent) await window._eoShowOpenError(e);
        return false;
      }
    }

    // Set by the start screen's Recover button, read here for the same reason
    // eo-pending-open is: the editor is mounted once, at startup, and
    // which one to mount is only known after Rust answers.
    var _recovering = (function checkPendingRecoverId() {
      var id = localStorage.getItem('eo-pending-recover-id');
      if (!id) return false;
      localStorage.removeItem('eo-pending-recover-id');

      startScreen.classList.add('hidden');
      // Only the id survives the reload: the name joins the text once loaded.
      window._eoShowOpening('');

      window.__TAURI__.core.invoke('recovery_load', { id: id }).then(function(session) {
        window._eoShowOpening(window._eoOpeningFileText(session.name));
        window._pendingFileData = {
          data: session.data,
          path: session.path,
          name: session.name,
          sourceName: session.source || null,
          // Replayed by _loadEditorBin right after the document is open.
          recovery: { id: session.id, changes: session.changes }
        };
        openEditor(session.docType);
      }).catch(function(e) {
        // Nothing is lost: the folder is still there and the start screen
        // will offer it again.
        window._eoLog('[RECOVER] load failed: ' + ((e && e.message) || e));
        window._eoHideOpening();
        startScreen.classList.remove('hidden');
      });
      return true;
    })();

    (function checkPendingOpen() {
      if (_recovering) return;
      var pending = null;
      try {
        pending = JSON.parse(localStorage.getItem('eo-pending-open') || 'null');
      } catch(e) {}
      localStorage.removeItem('eo-pending-open');
      if (!pending || !pending.token) return;

      startScreen.classList.add('hidden');
      window._eoShowOpening(window._eoOpeningFileText(pending.name));

      var openId = window._eoOpenPhases.begin();

      window._eoOpenWithEditor(pending, openId).catch(function(e) {
        window._eoOpenPhases.end();
        window._eoLog('[EO] Error reopening file:', e);
        window._eoHideOpening();
        startScreen.classList.remove('hidden');
        window._eoShowOpenError(e).catch(function(){});
      });
    })();

    // ── Recovered documents (crash recovery) ──
    //
    // Offered on the start screen rather than through a startup dialog: a modal
    // in front of someone who just wanted to open a file taxes the ordinary
    // case, and the folder is not going anywhere.
    var RECOVER_ICONS = { word: 'W', cell: 'X', slide: 'P', markdown: 'MD' };

    function _formatRecoverDate(ms) {
      try {
        return new Date(ms).toLocaleString(window._eoCurrentLang || 'en',
          { year: 'numeric', month: 'short', day: 'numeric',
            hour: '2-digit', minute: '2-digit' });
      } catch(e) {
        return '';
      }
    }

    function _recoverDocument(candidate) {
      // Markdown reopens in its own page, not in an editor.
      if (candidate.docType === 'markdown') {
        window._eoRecoverMarkdown(candidate.id);
        return;
      }
      // No session to end here: the start screen has no document open, so a
      // plain reload is the whole job.
      window._eoRecoverInEditor(candidate.id);
    }

    function _renderRecoverList(candidates) {
      var block = document.getElementById('recover-block');
      var list = document.getElementById('recover-list');
      list.textContent = '';
      block.hidden = candidates.length === 0;

      candidates.forEach(function(candidate) {
        var row = document.createElement('li');
        row.className = 'recover-item';
        if (candidate.path) row.title = candidate.path;

        var icon = document.createElement('span');
        icon.className = 'recover-icon';
        icon.textContent = RECOVER_ICONS[candidate.docType] || 'W';
        row.appendChild(icon);

        // User data: textContent so a name can never be parsed as markup.
        var name = document.createElement('span');
        name.className = 'recover-name';
        name.textContent = candidate.name;
        row.appendChild(name);

        var date = document.createElement('span');
        date.className = 'recover-date';
        date.textContent = _formatRecoverDate(candidate.modifiedMs);
        row.appendChild(date);

        [['recover', function() { _recoverDocument(candidate); }],
         ['discard', function() {
            window.__TAURI__.core.invoke('recovery_discard', { id: candidate.id })
              .then(_refreshRecoverList)
              .catch(function(e) { _log('[RECOVER] discard failed: ' + (e.message || e)); });
          }]].forEach(function(pair) {
          var button = document.createElement('button');
          button.type = 'button';
          button.className = 'recover-action';
          // data-i18n so the language selector repaints these too.
          button.dataset.i18n = pair[0];
          button.textContent = _t(pair[0]);
          button.addEventListener('click', pair[1]);
          row.appendChild(button);
        });

        list.appendChild(row);
      });
    }

    async function _refreshRecoverList() {
      try {
        _renderRecoverList(await window.__TAURI__.core.invoke('recovery_candidates'));
      } catch(e) {
        // The start screen comes up either way: a recovery that cannot be
        // listed is no reason to block opening anything else.
        document.getElementById('recover-block').hidden = true;
        _log('[RECOVER] candidates failed: ' + (e.message || e));
      }
    }

    document.getElementById('recover-discard-all').addEventListener('click', function() {
      window.__TAURI__.core.invoke('recovery_discard', {})
        .then(function() { document.getElementById('recover-block').hidden = true; })
        .catch(function(e) { _log('[RECOVER] discard all failed: ' + (e.message || e)); });
    });

    // ── Recent files (Issue #13) ──
    function _formatRecentDate(seconds) {
      try {
        return new Date(seconds * 1000).toLocaleDateString(window._eoCurrentLang || 'en',
          { year: 'numeric', month: 'short', day: 'numeric' });
      } catch(e) {
        return '';
      }
    }

    async function _openRecentFile(file) {
      // Silent so the message can be chosen here: recent_files_state only lists
      // files that exist, so a path still listed is damaged, not gone.
      // The list may have been on screen longer than its tokens last.
      var fresh = await window.__TAURI__.core.invoke('recent_files_state').catch(function() { return null; });
      var listed = fresh && fresh.files.filter(function(entry) { return entry.path === file.path; })[0];
      // Another open may have started during the request, or ended with a
      // document here: LocalFileOpen waits for it or opens a new window.
      var busy = window._eoIsOpening() || !window._eoOpensHere();
      if (busy && listed) {
        window.AscDesktopEditor.LocalFileOpen(listed);
        return;
      }
      // Busy and no longer listed: not opened here, only the message below.
      if (!busy && await _openPath(listed || file, true)) return;
      var state = null;
      try {
        state = await window.__TAURI__.core.invoke('recent_files_state');
      } catch(e) {
        _log('[EO] Recent files unavailable: ' + (e.message || e));
      }
      // Exact match: the clicked path is the backend's own string, unaltered.
      var stillListed = !!state && state.files.some(function(listed) {
        return listed.path === file.path;
      });
      await window._eoAfterOpenFailure(window.__TAURI__.dialog.message(
        _t(stillListed ? 'openErrorMsg' : 'openFailedMsg'),
        { title: _t('openFailed'), kind: 'error' }));
      if (state) _renderRecentFiles(state);
    }

    // Picks the start screen icon for a recent file from its extension.
    var RECENT_KINDS = {
      docx: 'word', doc: 'word', docm: 'word', dotx: 'word', odt: 'word', ott: 'word', rtf: 'word', txt: 'word',
      xlsx: 'cell', xls: 'cell', xlsm: 'cell', xltx: 'cell', ods: 'cell', ots: 'cell', csv: 'cell',
      pptx: 'slide', ppt: 'slide', pptm: 'slide', potx: 'slide', odp: 'slide', otp: 'slide',
      pdf: 'pdf', md: 'markdown', markdown: 'markdown'
    };

    function _recentKind(name) {
      var dot = name.lastIndexOf('.');
      if (dot < 0) return 'file';
      return RECENT_KINDS[name.slice(dot + 1).toLowerCase()] || 'file';
    }

    function _renderRecentFiles(state) {
      var list = document.getElementById('recent-list');
      var files = state.enabled ? state.files : [];

      document.getElementById('recent-remember').checked = state.enabled;
      // With the switch off the whole block collapses to the switch itself: a
      // heading with nothing under it reads as leftover UI.
      document.getElementById('recent-head').hidden = !state.enabled;
      document.getElementById('recent-empty').hidden = !state.enabled || files.length > 0;
      document.getElementById('recent-clear').hidden = state.files.length === 0;

      list.textContent = '';
      files.forEach(function(file) {
        var row = document.createElement('button');
        row.type = 'button';
        row.className = 'recent-item';
        row.title = file.path;
        var icon = document.createElement('span');
        icon.className = 'recent-icon';
        icon.dataset.kind = _recentKind(file.name);
        icon.setAttribute('aria-hidden', 'true');
        row.appendChild(icon);
        // File names are user data: build the row with textContent so a name
        // containing markup can never be parsed as HTML.
        var fields = [
          { className: 'recent-name', text: file.name },
          { className: 'recent-path', text: file.path },
          { className: 'recent-date', text: _formatRecentDate(file.openedAt) }
        ];
        fields.forEach(function(field) {
          var span = document.createElement('span');
          span.className = field.className;
          span.textContent = field.text;
          row.appendChild(span);
        });
        row.addEventListener('click', function() { _openRecentFile(file); });

        var item = document.createElement('li');
        item.appendChild(row);
        list.appendChild(item);
      });
    }

    async function _refreshRecentFiles() {
      try {
        _renderRecentFiles(await window.__TAURI__.core.invoke('recent_files_state'));
      } catch(e) {
        _log('[EO] Recent files unavailable: ' + (e.message || e));
      }
    }

    document.getElementById('recent-clear').addEventListener('click', function() {
      window.__TAURI__.core.invoke('clear_recent_files')
        .then(_refreshRecentFiles)
        .catch(function(e) { _log('[EO] Recent files clear failed: ' + (e.message || e)); });
    });

    _refreshRecentFiles();
    // Skipped while a recovery is on its way to the editor: the start screen
    // is leaving and that folder is this process's session now.
    if (!_recovering) _refreshRecoverList();

    // ── Language selector initialization ──
    function _updateStartScreenStrings() {
      document.documentElement.lang = window._eoCurrentLang;
      document.querySelectorAll('[data-i18n]').forEach(function(el) {
        el.textContent = _t(el.dataset.i18n);
      });
      document.querySelectorAll('[data-i18n-label]').forEach(function(el) {
        el.setAttribute('aria-label', _t(el.dataset.i18nLabel));
      });
    }

    (function initLangSelector() {
      var select = document.getElementById('lang-select');
      var langs = window._SUPPORTED_LANGS || [];

      for (var i = 0; i < langs.length; i++) {
        var opt = document.createElement('option');
        opt.value = langs[i].code;
        opt.textContent = langs[i].nativeName;
        if (langs[i].code === window._eoCurrentLang) opt.selected = true;
        select.appendChild(opt);
      }

      window._eoInitStartSettings({
        onLanguageChange: function() {
          _updateStartScreenStrings();
          // Dates in the list are formatted for the UI language.
          _refreshRecentFiles();
        },
        onRecentChange: _refreshRecentFiles
      });

      _updateStartScreenStrings();
    })();
