// The Lighting page's Fire cues tab: it keeps showing what is on as the lighting program changes, and says when a
// program cannot be asked. Run from the real scripts against a stand-in page.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const read = (path) => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');
const settle = () => new Promise((done) => setImmediate(done));

test('fired cues, chips and levels follow the program, and a silent program is named', async () => {
  class Node {
    constructor(tag) {
      Object.assign(this, { tagName: tag, childNodes: [], dataset: {}, value: '', hidden: false, nodeType: 1, text: '', style: {}, classes: new Set() });
      this.classList = {
        add: (c) => this.classes.add(c), remove: (c) => this.classes.delete(c), contains: (c) => this.classes.has(c),
        toggle: (c, on) => (on ? this.classes.add(c) : this.classes.delete(c)),
      };
    }
    get children() { return this.childNodes.filter((c) => c instanceof Node); }
    appendChild(child) { this.childNodes.push(child); child.parent = this; return child; }
    append(...children) { children.forEach((c) => this.appendChild(c)); }
    set textContent(t) { this.text = t; this.childNodes = []; }
    get textContent() { return this.text; }
    get nextElementSibling() { const all = this.parent.children; return all[all.indexOf(this) + 1]; }
    setAttribute() {}
    addEventListener(event, fn) { this['on' + event] = fn; }
    closest() { return null; }
    all() { return this.children.flatMap((c) => [c, ...c.all()]); }
    querySelectorAll() { return []; }
    querySelector() { return null; }
  }
  const ids = {};
  const $ = (id) => (ids[id] ||= new Node('div'));
  const everything = () => Object.values(ids).flatMap((n) => n.all());
  const document = {
    visibilityState: 'visible', getElementById: $, createElement: (tag) => new Node(tag),
    createTextNode: (t) => ({ nodeType: 3, textContent: t }), addEventListener() {},
    querySelectorAll: (q) => {
      const key = q.includes('[data-ltchip]') ? 'ltchip' : q.includes('[data-ltfader]') ? 'ltfader' : '';
      return everything().filter((n) => key && key in n.dataset);
    },
  };
  const lit = {};
  const window = {
    document, RelayAdmin: { $ }, addEventListener() {}, location: { hash: '#lighting' },
    RelayLayout: {
      draw: (holder, page) => Object.fromEntries(page.items.map((i) => [i.id, i.id])),
      update: (id, props) => { lit[id] = props.lit; },
    },
  };
  const answer = {
    active: true, can_list: true, state: {}, levels: { s1: 20 },
    programs: [{ id: 'main', backend: 'qlcplus', active: true, can_report_state: true }, { id: 'p2', backend: 'lightkey', active: true, can_report_state: false }],
    backends: [{ id: 'qlcplus', label: 'QLC+', fields: [] }, { id: 'lightkey', label: 'Lightkey', fields: [] }],
    cues: [{ id: '1', name: 'Red', kind: 'button' }, { id: '2', name: 'Blue', kind: 'button' }, { id: 's1', name: 'Keys', kind: 'slider' }],
    pages: [{ id: 'a', name: 'Test', cols: 2, rows: 2, cues: [{ id: '1', name: 'Red' }, { id: 'p2:Page:Cue', name: 'Green' }, { id: 's1', name: 'Keys' }] }],
  };
  window.fetch = async () => ({ ok: true, status: 200, json: async () => JSON.parse(JSON.stringify(answer)) });
  let tick;
  const context = vm.createContext({ window, document, location: window.location, setTimeout, clearTimeout, setInterval: (fn) => { tick = fn; } });
  vm.runInContext(read('app/static/relay-ui.js'), context);
  context.relayUI = window.relayUI;
  vm.runInContext(read('app/modules/lighting/static/lighting.js'), context);
  await settle();

  assert.equal(lit['1'], false);
  assert.match($('ltNoState').textContent, /Lightkey/);
  assert.equal($('ltNoState').hidden, false);

  answer.state = { 1: true, 2: true };
  answer.levels = { s1: 75 };
  await tick();
  assert.equal(lit['1'], true, 'the page button lights');
  const chip = everything().find((n) => n.dataset.ltchip === '2');
  assert.ok(chip.classList.contains('primary'), 'so does a cue on no page');
  const fader = everything().find((n) => n.dataset.ltfader === 's1');
  assert.equal(String(fader.value), '75');
  assert.equal(fader.nextElementSibling.textContent, '75%');
});
