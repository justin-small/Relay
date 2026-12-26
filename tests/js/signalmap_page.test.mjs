/*
 * The Signal map page: typed text stays until it is saved (BLD-20), and lines Dante has not checked yet are not counted
 * as received (BLD-21). The real page script against a small stand-in for the browser.
 *
 * Run: node --test tests/js/
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import vm from "node:vm";

class Node_ {
  constructor(tag) { this.tagName = tag.toUpperCase(); this.childNodes = []; this.attrs = {}; this.dataset = {}; this.style = {}; this.on = {}; this.className = ""; this.hidden = false; this._text = ""; this.value = ""; this.type = ""; this.disabled = false; }  // relayUI.el sets only properties a node has
  get nodeType() { return 1; }
  get children() { return this.childNodes.filter((c) => c.nodeType === 1); }
  get options() { return this.children; }
  appendChild(n) { this.childNodes.push(n); n.parent = this; return n; }
  append(...nodes) { nodes.forEach((n) => this.appendChild(n)); }
  replaceChildren(...nodes) { this.childNodes = []; this.append(...nodes); }
  replaceWith() {}
  setAttribute(k, v) { this.attrs[k] = String(v); }
  addEventListener(type, fn) { (this.on[type] ||= []).push(fn); }
  fire(type) { (this.on[type] || []).forEach((fn) => fn.call(this, { target: this })); }
  getClientRects() { return []; }
  get textContent() { return this._text + this.childNodes.map((c) => c.textContent).join(""); }
  set textContent(v) { this._text = String(v); this.childNodes = []; }
  get classList() { return { add() {}, remove() {}, toggle() {}, contains: (c) => this.className.split(" ").includes(c) }; }
  querySelectorAll() { return []; }
}
class Text_ { constructor(t) { this.textContent = t; } get nodeType() { return 3; } }

const settle = async () => { for (let i = 0; i < 20; i++) await new Promise(setImmediate); };

const line = (state) => ({ ch: "1", name: "Pastor", port: "", socket: "", upstream: "", live: { state, source: state === "ok" ? "Desk 01" : "", why: "", via: null, receivers: [] } });
const state = (over = {}) => ({ saved: { text: "saved list", at: "2026-01-01T10:00:00Z", by: "" }, dante: true, rows: [], unpatched: [], problems: [], desks: [], ...over });

/** The page after relay-ui.js, showing `first`; `tick` is the five-second refresh. */
async function page(first) {
  const byId = {};
  const $ = (id) => (byId[id] ||= new Node_("div"));
  let answer = first;
  let tick;
  const win = {
    document: { createElement: (t) => new Node_(t), createTextNode: (t) => new Text_(t), getElementById: $, querySelectorAll: () => [], activeElement: null, hidden: false },
    fetch: async () => ({ ok: true, status: 200, json: async () => answer }),
    RelayAdmin: { $, okMsg() {} },
    setTimeout: () => 0, clearTimeout() {}, setInterval: (fn) => { tick = fn; return 0; },
    addEventListener() {},
  };
  win.window = win;
  vm.createContext(win);
  const load = (file) => vm.runInContext(readFileSync(new URL("../../app/" + file, import.meta.url), "utf8"), win);
  load("static/relay-ui.js");
  Object.assign(win.relayUI, { can: () => true, shown: () => true });
  load("modules/signalmap/static/signalmap.js");
  await settle();
  const refresh = async (next = answer) => { answer = next; tick(); await settle(); };
  return { $, refresh };
}

describe("the Signal map page", () => {
  it("keeps text typed into the patch list through the next refresh", async () => {
    const p = await page(state());
    assert.equal(p.$("smText").value, "saved list");
    p.$("smText").value = "a new list";
    p.$("smText").fire("input");
    await p.refresh();
    assert.equal(p.$("smText").value, "a new list");
  });

  it("does not call unchecked lines received", async () => {
    const p = await page(state({ rows: [line("unknown")] }));
    assert.equal(p.$("smSum").textContent, "1 not checked yet");
    assert.match(p.$("smUnpatched").textContent, /^Not checked yet/);
    await p.refresh(state({ rows: [line("ok"), line("missing"), line("unknown")] }));
    assert.equal(p.$("smSum").textContent, "1 to look at, 1 not checked yet");
    await p.refresh(state({ rows: [line("ok")] }));
    assert.equal(p.$("smSum").textContent, "all received");
  });

  it("counts a name two devices share apart, and says which devices they are", async () => {
    const twin = line("ambiguous");
    twin.live.candidates = [
      { source: "Pastor@A", device: "A", ips: ["10.0.0.1"], model: "DT168", reachable: true, missed: false, via: { switch: "Stage", port: 7, label: "" }, receivers: [{ device: "Desk", channel: 1 }] },
      { source: "Pastor@B", device: "B", ips: ["10.0.0.2"], model: "", reachable: false, missed: true, via: null, receivers: [] },
    ];
    const p = await page(state({ rows: [line("ok"), twin] }));
    assert.equal(p.$("smSum").textContent, "1 ambiguous");
    for (const id of ["smRows", "smGraph"]) {
      assert.match(p.$(id).textContent, /Pastor@A · 10\.0\.0\.1 · DT168 · Stage port 7 · received by Desk 1/, id);
      assert.match(p.$(id).textContent, /Pastor@B · 10\.0\.0\.2 · not found by the last look · nobody receives it/, id);
    }
  });

  it("says when an imported list was read, and that a newer show is there", async () => {
    const origin = { desk: "d1", name: "Avantis", file: "easter.tar.gz", read_at: 1000, newer: false };
    const saved = { text: "saved list", at: "2026-01-01T10:00:00Z", by: "", origin };
    const p = await page(state({ saved }));
    const read = new Date(1000 * 1000).toLocaleString();
    assert.ok(p.$("smSaved").textContent.includes("From Avantis's show file easter.tar.gz, read " + read + "."), p.$("smSaved").textContent);
    assert.doesNotMatch(p.$("smSaved").textContent, /newer show/);
    const desks = [{ id: "d1", name: "Avantis", file: "easter2.tar.gz", channels: 3, read_at: 2000 }];
    await p.refresh(state({ saved: { ...saved, origin: { ...origin, newer: true } }, desks }));
    assert.match(p.$("smSaved").textContent, /A newer show has been read for this desk/);
    assert.ok(p.$("smDesk").textContent.includes("read " + new Date(2000 * 1000).toLocaleString()));
  });
});
