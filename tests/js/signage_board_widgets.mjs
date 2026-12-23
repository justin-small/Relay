// Run by tests/test_signage_live.py: draws the signage widgets of one board with the real layout scripts, from what the
// server answered (RELAY_BOARD_ANSWER: {items, data}), and prints what a screen would show.
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const read = (path) => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');
const { items, data } = JSON.parse(readFileSync(process.env.RELAY_BOARD_ANSWER, 'utf8'));

class Node {
  constructor(tag) {
    Object.assign(this, { tagName: tag, childNodes: [], dataset: {}, className: '', title: '', tabIndex: -1, nodeType: 1, text: '' });
    this.style = { setProperty() {} };
    const names = () => this.className.split(' ').filter(Boolean);
    this.classList = {
      add: (...more) => { this.className = [...new Set([...names(), ...more])].join(' '); },
      remove: (...less) => { this.className = names().filter((n) => !less.includes(n)).join(' '); },
      contains: (name) => names().includes(name),
      toggle: (name, on) => this.classList[on ? 'add' : 'remove'](name),
    };
  }
  appendChild(child) { this.childNodes.push(child); return child; }
  set textContent(t) { this.text = String(t); this.childNodes = []; }
  get textContent() { return this.text + this.childNodes.map((c) => c.textContent).join(''); }
  setAttribute() {}
  addEventListener() {}
  all() { return this.childNodes.flatMap((c) => [c, ...(c.all ? c.all() : [])]); }
}

const document = {
  createElement: (tag) => new Node(tag),
  createElementNS: (_, tag) => new Node(tag),
  createTextNode: (t) => ({ nodeType: 3, textContent: t }),
  querySelectorAll: () => [],
  addEventListener() {},
};
const window = { document, addEventListener() {} };
const context = vm.createContext({ window, document, setInterval() {}, setTimeout() {} });
vm.runInContext(read('app/static/relay-ui.js'), context);
context.relayUI = window.relayUI;
vm.runInContext(read('app/static/layout-render.js'), context);

const drawn = window.RelayLayout.draw(new Node('div'), { cols: 12, rows: 8, items }, () => {});
const out = {};
for (const item of items) {
  const widget = drawn[item.id];
  window.RelayLayout.update(widget, data[item.id]);
  const list = widget.all().find((n) => n.className === 'rl-list');
  out[item.id] = list
    ? { rows: list.childNodes.map((row) => [row.textContent, row.classList.contains('rl-cur')]) }
    : { text: widget.textContent, lit: widget.classList.contains('rl-lit') };
}
process.stdout.write(JSON.stringify(out));
