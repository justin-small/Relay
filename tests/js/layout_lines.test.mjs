// A board's "lines" widget (wireless mic levels, REAPER's meters): every line sent is drawn, and what is past the most is counted.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

class Node {
  constructor() {
    Object.assign(this, { childNodes: [], dataset: {}, className: '', textContent: '', vars: {} });
    this.style = { setProperty: (k, v) => { this.vars[k] = v; } };
    this.names = new Set();
    this.classList = { add: (n) => this.names.add(n), toggle: (n, on) => { if (on) this.names.add(n); else this.names.delete(n); } };
  }
  appendChild(child) { this.childNodes.push(child); return child; }
  setAttribute() {}
  addEventListener() {}
}
const read = (path) => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');
const document = { createElement: () => new Node(), createElementNS: () => new Node(), createTextNode: (t) => ({ textContent: t }), querySelectorAll: () => [], addEventListener() {} };
const window = { document, addEventListener() {} };
const context = vm.createContext({ window, document, setInterval() {}, setTimeout() {} });
vm.runInContext(read('app/static/relay-ui.js'), context);
context.relayUI = window.relayUI;
vm.runInContext(read('app/static/layout-render.js'), context);

function shown(count) {
  const widget = window.RelayLayout.item({ id: 'w', kind: 'lines', title: 'Mics' });
  window.RelayLayout.update(widget, { lines: Array.from({ length: count }, (_, i) => 'Mic ' + (i + 1)) });
  const box = widget._rl.lines;
  return { texts: box.childNodes.map((n) => n.textContent + n.childNodes.map((c) => c.textContent).join('')), many: box.names.has('rl-many'), cols: box.vars['--rl-cols'], rows: box.vars['--rl-rows'] };
}

test('six lines or fewer stay large', () => {
  const six = shown(6);
  assert.equal(six.texts.length, 6);
  assert.equal(six.many, false);
});

test('a longer roster is drawn whole, in two columns once it is long', () => {
  const ten = shown(10), all = shown(32);
  assert.deepEqual([ten.texts.length, ten.texts[9], ten.many, ten.cols, ten.rows], [10, 'Mic 10', true, '1', '10']);
  assert.deepEqual([all.texts.length, all.texts[31], all.cols, all.rows], [32, 'Mic 32', '2', '16']);
});

test('what does not fit is counted', () => {
  const many = shown(40);
  assert.equal(many.texts.length, 32);
  assert.equal(many.texts[31], '+9 more');
});
