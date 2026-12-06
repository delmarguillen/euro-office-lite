// Checks where sdkjs asks for a hyphenation dictionary: through the shim's
// getDictionariesPath, at the same ascdesktop base the spell checker uses.
// The frontend origin answers a missing file with index.html and 200, which
// sdkjs takes for a dictionary; the ascdesktop handler answers 404.
//
// The loader is src/sdkjs/common/libfont/engine.js, run here as it is.
//
// Run: git submodule update --init --depth 1 src/sdkjs
//      node scripts/test-bridge-hyphen-dictionaries.mjs [path/to/bridge.js]
import { check, finish, loadBridge, loadSdkjsSnippet } from './bridge-test-harness.mjs';

const results = [];

// The URL sdkjs's hyphenation loader requests for `langName`.
async function hyphenationUrl(platform, langName) {
  const bridge = await loadBridge({ platform });
  const requested = [];
  bridge.sandbox.XMLHttpRequest = class {
    open(method, url) { requested.push(url); }
    overrideMimeType() {}
    send() {}
  };
  await loadSdkjsSnippet(bridge, 'src/sdkjs/common/libfont/engine.js',
    'function Hyphenation()', 'window["AscHyphenation"] = new Hyphenation();');
  bridge.run(`AscHyphenation._loadDictionaryAttemt('2055', '${langName}', function() {});`);
  // Guarded, so an older bridge fails the checks instead of throwing.
  const shimBase = bridge.run('AscDesktopEditor.getDictionariesPath ? AscDesktopEditor.getDictionariesPath() : null');
  const spellBase = bridge.run('SpellCheckBridge.dictionariesPath ? SpellCheckBridge.dictionariesPath() : undefined');
  bridge.stopTimers();
  return { url: requested[0], shimBase, spellBase };
}

const linux = await hyphenationUrl('Linux x86_64', 'de_CH');
check(results, 'Linux: de_CH is asked from the ascdesktop handler',
  linux.url === 'ascdesktop://dictionaries/de_CH/hyph_de_CH.dic', linux.url);
check(results, 'Linux: the base is the spell checker\'s, with a final slash',
  linux.shimBase === linux.spellBase + '/', linux.shimBase);

const windows = await hyphenationUrl('Win32', 'de_CH');
check(results, 'Windows: de_CH is asked from ascdesktop.localhost',
  windows.url === 'http://ascdesktop.localhost/dictionaries/de_CH/hyph_de_CH.dic', windows.url);
check(results, 'Windows: the base is the spell checker\'s, with a final slash',
  windows.shimBase === windows.spellBase + '/', windows.shimBase);

const english = await hyphenationUrl('Linux x86_64', 'en_US');
check(results, 'a bundled language takes the same road',
  english.url === 'ascdesktop://dictionaries/en_US/hyph_en_US.dic', english.url);

finish(results);
