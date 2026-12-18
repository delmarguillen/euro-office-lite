// node scripts/test-bridge-menu-shortcuts.mjs [path/to/bridge.js]
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { loadBridge } from './bridge-test-harness.mjs';

const editor = await readFile(new URL('../src/editor-patches.js', import.meta.url), 'utf8');

function element() {
  return {
    children: [],
    dataset: {},
    replaceChildren() { this.children = []; },
    appendChild(child) { this.children.push(child); },
    append(...children) { this.children.push(...children); },
    removeAttribute(name) { delete this[name]; },
    setAttribute(name, value) { this[name] = value; }
  };
}

function checkMenu(bridge, type, rows) {
  const doc = {
    head: element(),
    body: element(),
    createElement: element,
    getElementById: id => doc.head.children.find(child => child.id === id),
    querySelectorAll: selector => selector.split(',').includes(save.selector) ? [save] : []
  };
  const save = menuNode('#fm-btn-save > a');
  const paste = menuNode('a.menu-item > .menu-item-icon.btn-paste');
  let inserted;
  let update;
  let bindings = null;
  const shortcuts = {
    getShortcutsByActionType(action) {
      assert.equal(action, 'Save');
      return bindings;
    },
    updateShortcutHints(hints) {
      update = hints.Save.applyCallback;
      update();
    }
  };
  const app = { word: 'DE', slide: 'PE', cell: 'SSE', pdf: 'PDFE' }[type];
  bridge.sandbox.frame = {
    [app]: {
      getController(name) {
        assert.equal(name, 'Common.Controllers.Shortcuts');
        return shortcuts;
      }
    },
    document: doc,
    MutationObserver: class {
      constructor(callback) { inserted = callback; }
      observe() {}
    }
  };
  bridge.sandbox.AscDesktopEditor._currentDocType = type;
  bridge.run('_installMenuShortcuts(frame)');
  bridge.run('_installMenuShortcuts(frame)');
  assert.equal(doc.head.children.length, 1);
  assert.equal(save.link['aria-keyshortcuts'], rows.find(row => row.label === 'shortcutSave').aria);
  const mac = bridge.sandbox.navigator.platform === 'MacIntel';
  bindings = [{
    keys: mac ? ['⌘', '⌥', 'K'] : ['Ctrl', 'Alt', 'K'],
    ascShortcut: {
      asc_IsCommand: () => mac,
      asc_IsCtrl: () => !mac,
      asc_IsAlt: () => true,
      asc_IsShift: () => false
    }
  }];
  update();
  assert.equal(save.link['data-eo-key'], mac ? '⌥⌘K' : 'Ctrl+Alt+K');
  assert.equal(save.link['aria-keyshortcuts'], mac ? 'Alt+Meta+K' : 'Control+Alt+K');
  const rebuilt = menuNode(save.selector);
  inserted([{ addedNodes: [rebuilt] }]);
  assert.equal(rebuilt.link['data-eo-key'], save.link['data-eo-key']);
  bindings = [];
  update();
  assert.equal(save.link['data-eo-key'], undefined);
  assert.equal(save.link['aria-keyshortcuts'], undefined);
  inserted([{ addedNodes: [paste] }]);
  assert.equal(paste.link['data-eo-key'], rows.find(row => row.label === 'shortcutPaste').display);
}

function menuNode(selector) {
  const link = element();
  return {
    selector, link, nodeType: 1,
    closest: () => link,
    matches: query => query.split(',').includes(selector)
  };
}

for (const platform of ['Win32', 'Linux x86_64', 'MacIntel']) {
  const bridge = await loadBridge({ platform });
  try {
    const mac = platform === 'MacIntel';
    const { sandbox } = bridge;
    assert.equal(typeof sandbox._eoEditorShortcuts, 'function', 'missing shortcut catalog');
    bridge.run(editor.slice(editor.indexOf('function _installMenuShortcuts('),
                            editor.indexOf('function _installFrameDiagnostics(')));
    const list = element();
    sandbox.document.getElementById = id => id === 'editor-shortcuts' ? list : null;
    sandbox.document.createElement = element;
    sandbox._eoInitShortcutReference();
    for (const type of ['word', 'cell', 'slide', 'pdf']) {
      const rows = sandbox._eoEditorShortcuts(type);
      const letters = type === 'pdf' ? 'OSSPXCV' : 'NOSSPXCV';
      assert.equal(rows.length, letters.length);
      rows.forEach((row, index) => {
        const shift = row.label === 'shortcutSaveAs';
        const key = letters[index];
        assert.equal(row.aria, (mac ? 'Meta+' : 'Control+') + (shift ? 'Shift+' : '') + key);
        assert.equal(row.display, (mac ? (shift ? '⇧⌘' : '⌘') : (shift ? 'Ctrl+Shift+' : 'Ctrl+')) + key);
        assert.ok(!/print-with-preview|save-copy/.test(row.selector));
        if (shift) assert.equal(row.selector, type === 'pdf' ? '#fm-btn-save-desktop > a' : '#fm-btn-download > a');
        const term = list.children.findIndex(child => child.dataset.i18n === row.label);
        assert.ok(term >= 0);
        assert.equal(list.children[term + 1].children[0].textContent, row.display);
        for (const strings of Object.values(sandbox._UI_STRINGS)) {
          assert.ok(strings.editorShortcuts && strings[row.label]);
        }
      });
      checkMenu(bridge, type, rows);
    }
  } finally {
    bridge.stopTimers();
  }
}
console.log('Menu shortcuts and reference passed on all platform fixtures.');
