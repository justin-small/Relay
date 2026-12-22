// Boards → Run asks before it presses a button that asks on the board screen (a DMX look). Run from the real scripts
// against a stand-in page.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const read = (path) => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');
const settle = () => new Promise((done) => setImmediate(done));

class Node {
  constructor(tag) {
    Object.assign(this, { tagName: tag, childNodes: [], dataset: {}, value: '', nodeType: 1, text: '', style: {} });
    this.classList = { add() {}, remove() {}, toggle() {}, contains: () => false };
  }
  get children() { return this.childNodes.filter((c) => c instanceof Node); }
  appendChild(child) { this.childNodes.push(child); return child; }
  append(...children) { children.forEach((c) => this.appendChild(c)); }
  set textContent(t) { this.text = t; this.childNodes = []; }
  get textContent() { return this.text + this.childNodes.map((c) => c.textContent).join(''); }
  setAttribute() {}
  addEventListener(event, fn) { this['on' + event] = fn; }
  querySelector() { return null; }
  all() { return this.children.flatMap((c) => [c, ...c.all()]); }
}

test('a look is pressed only after the question is answered; release needs none', async () => {
  const ids = {};
  const $ = (id) => (ids[id] ||= new Node('div'));
  const document = {
    getElementById: $, createElement: (tag) => new Node(tag), addEventListener() {},
    createTextNode: (t) => ({ nodeType: 3, textContent: t }),
  };
  const item = (id, action) => ({ id, type: 'dmx.button', x: 0, y: 0, w: 2, h: 1, props: { action }, style: { label: id } });
  const frame = {
    boards: [{ id: 'b', name: 'B', place: '', public: false, ratio: '16:9', cols: 12, rows: 8, rotation: { mode: 'one', schedule: [] },
      pages: [{ id: 'p1', name: 'Page 1', items: [item('Blackout', 'blackout'), item('Release', 'release')] }] }],
    catalogue: [{ type: 'dmx.button', name: 'DMX look', kind: 'button', fields: [], confirm: 'Change the lights?' }],
    live: {}, templates: [], now: Date.now() / 1000,
  };
  const pressed = [];
  const window = {
    document, addEventListener() {}, location: { hash: '#boards' }, RelayLayout: { look: () => ({ bg: '' }), area() {}, draw: () => ({}), update() {} },
  };
  window.fetch = async (url, init) => {
    if (init?.method === 'POST') pressed.push(url);
    return { ok: true, status: 200, json: async () => JSON.parse(JSON.stringify(url.endsWith('/live') ? { live: {}, now: frame.now } : frame)) };
  };
  const context = vm.createContext({
    window, document, location: window.location, setTimeout: () => 0, clearTimeout() {}, setInterval() {},
    fetch: window.fetch, requestAnimationFrame() {}, RelayBoardLive: { start: () => ({ stop() {} }), rotation: () => '' },
  });
  vm.runInContext(read('app/static/relay-ui.js'), context);
  context.relayUI = window.relayUI;
  const asked = [];
  let answer = false;
  window.relayUI.confirm = async (text) => { asked.push(text); return answer; };
  window.relayUI.can = () => true;
  vm.runInContext(read('app/static/boards.js'), context);
  await settle();

  const button = (text) => [$('bdStatus'), $('bdMain')].flatMap((r) => r.all()).find((n) => n.tagName === 'button' && n.textContent === text);
  await button('Run').onclick();
  await button('Blackout').onclick();
  assert.deepEqual([asked, pressed], [['Change the lights?'], []], 'refused, so nothing is sent');
  answer = true;
  await button('Blackout').onclick();
  await button('Release').onclick();
  assert.equal(asked.length, 2, 'release is not asked about');
  assert.deepEqual(pressed, ['/board/b/_/press/Blackout', '/board/b/_/press/Release']);
});
