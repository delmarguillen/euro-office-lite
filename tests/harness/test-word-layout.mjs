// Exercise the real Layout probe against a disposable toolbar in one JS context.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';

const read = name => readFileSync(new URL(name, import.meta.url), 'utf8');
const probe = runInNewContext('(' + read('probes/word-layout.js') + ')');

for (const unit of ['inch', 'pt']) {
  const inch = unit === 'inch';
  const values = [inch ? '0.5 "' : '36 pt', inch ? '0.25 "' : '18 pt', '6 pt', '12 pt'];
  const names = ['numIndentsLeft', 'numIndentsRight', 'numSpacingBefore', 'numSpacingAfter'];
  const toolbar = {};
  const fields = values.map((value, i) => ({
    value, offsetWidth: 10, offsetHeight: 10,
    getBoundingClientRect: () => ({ left: 10 * i, top: 0, width: 10, height: 10 })
  }));
  names.forEach((name, i) => { toolbar[name] = { $input: [fields[i]] }; });
  const frames = [];
  let covered = -1;
  const win = {
    document: {
      getElementById: id => id === 'layout' && { offsetWidth: 30, click() {} },
      elementFromPoint(x) {
        const i = Math.floor(x / 10);
        return i === covered ? null : fields[i];
      }
    },
    getComputedStyle: () => ({ visibility: 'visible' }),
    requestAnimationFrame: fn => frames.push(fn),
    DE: { getController: () => ({ getView: () => toolbar }) },
    Common: { Utils: { Metric: { getCurrentMetric: () => inch ? 2 : 1, getSpacingMetric: () => 1 } } }
  };
  const need = (obj, path) => path.split('.').reduce((o, part) => o[part], obj);
  const run = step => probe([step, unit], null, win, need);
  const sample = () => run('read');
  const spec = read('cases/docx-layout-' + unit + '.toml');
  const matches = Array.from(spec.matchAll(/^match_\d+ = '([^']+)'/gm), m => new RegExp(m[1]));
  assert.equal(matches.length, 4);
  const accepted = lines => matches.every(pattern => lines.some(line => pattern.test(line)));

  assert.equal(run('show'), 'OK Layout');
  frames.shift()();
  assert.throws(sample, /waiting for Layout paint/);
  frames.shift()();
  const pending = () => assert.throws(sample, /waiting for stable Layout fields/);
  pending();
  assert.ok(accepted(sample()));
  for (let i = 0; i < fields.length; i++) {
    covered = i;
    assert.throws(sample, /obscured Layout field/);
    covered = -1;
    pending();
    assert.ok(accepted(sample()));
    fields[i].offsetWidth = 0;
    assert.throws(sample, /hidden Layout field/);
    fields[i].offsetWidth = 10;
    pending();
    assert.ok(accepted(sample()));
    fields[i].value = values[i].split(' ')[0] + ' cm';
    assert.throws(sample, /wrong visible unit/);
    fields[i].value = values[i];
    pending();
    assert.ok(accepted(sample()));
    const wrong = '99 ' + values[i].split(' ')[1];
    fields[i].value = wrong;
    pending();
    assert.equal(accepted(sample()), false);
    for (let j = 0; j < 6; j++) {
      fields[i].value = j % 2 ? wrong : values[i];
      pending();
    }
    fields[i].value = values[i];
    pending();
    assert.ok(accepted(sample()));
  }
}
