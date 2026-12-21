// The Lighting page's Builder tab: what it sends for the rows an admin fills in, run from the real scripts against a
// stand-in page.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const read = (path) => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');

test('the builder sends its rows with the show file and downloads the answer', async () => {
  const clicked = [];
  const sent = [];
  class Node {
    constructor(tag) {
      Object.assign(this, { tagName: tag, childNodes: [], dataset: {}, value: '', hidden: false, nodeType: 1, text: '', style: {} });
      this.classList = { toggle() {}, add() {}, remove() {} };
    }
    get children() { return this.childNodes.filter((c) => c instanceof Node); }
    appendChild(child) {
      this.childNodes.push(child);
      child.parent = this;
      if (this.tagName === 'select' && !this.value) this.value = child.value;
      return child;
    }
    append(...children) { children.forEach((c) => this.appendChild(c)); }
    set textContent(t) { this.text = t; this.childNodes = []; }
    get textContent() { return this.text; }
    setAttribute() {}
    addEventListener(event, fn) { this['on' + event] = fn; }
    all() { return this.children.flatMap((c) => [c, ...c.all()]); }
    querySelectorAll(q) { return this.all().filter((n) => (q === 'select' ? n.tagName === 'select' : q === '[data-name]' && 'name' in n.dataset)); }
    get selectedOptions() { return this.children.filter((o) => o.selected); }
    click() { clicked.push(this); return this.onclick && this.onclick(); }
  }
  const ids = {};
  const $ = (id) => (ids[id] ||= new Node('div'));
  const document = { getElementById: $, createElement: (tag) => new Node(tag), createTextNode: (t) => ({ nodeType: 3, textContent: t }), querySelectorAll: () => [], addEventListener() {} };
  const window = { document, RelayAdmin: { $ }, addEventListener() {}, location: { hash: '' } };
  window.fetch = async (path, init) => {
    sent.push([path, JSON.parse(init.body)]);
    const answer = path.endsWith('/read') ? { fixtures: [{ id: 0, name: 'Par' }], functions: [{ name: 'Old', kind: 'scene' }] } : { file: '<Workspace/>' };
    return { ok: true, status: 200, json: async () => answer };
  };
  const context = vm.createContext({ window, document, location: window.location, Blob, URL: { createObjectURL: () => 'blob:x', revokeObjectURL() {} }, setTimeout, clearTimeout, setInterval: () => 0 });
  vm.runInContext(read('app/static/relay-ui.js'), context);
  context.relayUI = window.relayUI;
  vm.runInContext(read('app/modules/lighting/static/lighting.js'), context);

  $('ltbFile').files = [{ name: 'Sunday.qxw', text: async () => 'the file' }];
  await $('ltbFile').onchange();
  const named = (box, value) => { box.all().find((n) => 'name' in n.dataset).value = value; };
  $('ltbAddScene').onclick();
  named($('ltbScenes'), 'Red');
  $('ltbAddChaser').onclick();
  named($('ltbChasers'), 'Pulse');
  $('ltbChasers').all().find((n) => n.tagName === 'button' && n.childNodes[0].textContent === 'Add a scene to it').click();
  $('ltbAddStep').onclick();
  $('ltbShowName').value = 'Song';
  await $('ltbBuild').onclick();

  assert.deepEqual(sent, [
    ['/api/admin/lighting/builder/read', { show: 'the file' }],
    ['/api/admin/lighting/builder', {
      show: { file: 'the file', name: 'Song', steps: [{ use: 'Old', start: 0, seconds: 10 }] },
      scenes: [{ name: 'Red', color: '#ffffff', level: 100, fade: 0, fixtures: [] }],
      chasers: [{ name: 'Pulse', hold: 2, fade: 0, loop: true, steps: ['Old'] }],
    }],
  ]);
  const options = $('ltbSteps').all().filter((n) => n.tagName === 'option').map((o) => o.value);
  assert.deepEqual(options, ['Old', 'Red', 'Pulse']);
  assert.equal(clicked.at(-1).download, 'Sunday-relay.qxw');
  assert.equal($('ltErr').textContent, '');
});
