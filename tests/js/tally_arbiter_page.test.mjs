/*
 * The Tally Arbiter page's pinned numbers (#1226): whether each one's device is there, pinning and unpinning, and a choice
 * being made kept through the refresh. The real page script against a small stand-in for the browser.
 *
 * Run: node --test tests/js/
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { it } from "node:test";
import vm from "node:vm";

class Node_ {
  constructor(tag) { Object.assign(this, { tagName: tag.toUpperCase(), childNodes: [], attrs: {}, dataset: {}, style: {}, on: {}, className: "", hidden: false, _text: "", value: "", type: "", disabled: false }); }
  get nodeType() { return 1; }
  appendChild(n) { this.childNodes.push(n); return n; }
  append(...nodes) { nodes.forEach((n) => this.appendChild(typeof n === "object" ? n : new Text_(n))); }
  replaceChildren(...nodes) { this.childNodes = []; this.append(...nodes); }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  addEventListener(type, fn) { (this.on[type] ||= []).push(fn); }
  click() { (this.onclick ? [this.onclick] : this.on.click || []).forEach((fn) => fn.call(this, { target: this, preventDefault() {} })); }
  get classList() { return { add() {}, remove() {}, toggle() {}, contains: (c) => this.className.split(" ").includes(c) }; }
  get textContent() { return this._text + this.childNodes.map((c) => c.textContent).join(""); }
  set textContent(v) { this._text = String(v); this.childNodes = []; }
  find(test) { return test(this) ? this : this.childNodes.map((c) => c.find?.(test)).find(Boolean); }
}
class Text_ { constructor(t) { this.textContent = String(t); } get nodeType() { return 3; } }

const settle = async () => { for (let i = 0; i < 20; i++) await new Promise(setImmediate); };

const state = (over = {}) => ({
  host: "10.0.0.5", port: 4455, configured: true, connected: true, error: "", cameras: [],
  devices: [{ id: "x1", name: "Camera", at: 1 }, { id: "x2", name: "Camera", at: 2 }], pins: [], ...over,
});

it("shows, pins and unpins numbers", async () => {
  const byId = {}, sent = [];
  const $ = (id) => (byId[id] ||= new Node_("div"));
  let answer = state({
    pins: [{ n: 1, device: "x1", name: "Camera", available: true }, { n: 2, device: "gone", name: "Wide", available: false }],
  });
  let tick;
  const win = {
    document: { createElement: (t) => new Node_(t), createTextNode: (t) => new Text_(t), getElementById: $, querySelectorAll: () => [], hidden: false },
    fetch: async (url, opts) => { if (opts?.method === "PUT") sent.push([url, JSON.parse(opts.body)]); return { ok: true, status: 200, json: async () => answer }; },
    RelayAdmin: { $, okMsg() {} },
    setTimeout: () => 0, clearTimeout() {}, setInterval: (fn) => { tick = fn; return 0; }, addEventListener() {},
  };
  win.window = win;
  vm.createContext(win);
  const load = (file) => vm.runInContext(readFileSync(new URL("../../app/" + file, import.meta.url), "utf8"), win);
  load("static/relay-ui.js");
  Object.assign(win.relayUI, { can: () => true });
  load("modules/tally_arbiter/static/tally_arbiter.js");
  await settle();

  assert.match($("taPins").textContent, /1\. Camera Device ID x1pinned.*2\. Wide Device ID goneunavailable/);
  assert.match($("taDevice").textContent, /1\. Camera \(ID x1\)2\. Camera \(ID x2\)/, "two of one name are told apart");

  // Nothing chosen would mean unpin, so it is not sent.
  $("taNumber").value = "2";
  $("taPin").click();
  await settle();
  assert.deepEqual([sent, $("taErr").textContent], [[], "Choose a device."]);

  $("taDevice").value = "x2";
  answer = state({ ...answer, cameras: [{ n: 1, name: "Camera", program: true, preview: false }] });
  tick();
  await settle();
  assert.equal($("taDevice").value, "x2", "a refresh keeps the choice");
  $("taPin").click();
  await settle();
  $("taPins").find((n) => n.attrs?.["aria-label"] === "Unpin camera 1").click();
  await settle();
  const pins = "/api/admin/tally-arbiter/pins";
  assert.deepEqual(sent, [[pins, { n: 2, device: "x2" }], [pins, { n: 1, device: "" }]]);
});
