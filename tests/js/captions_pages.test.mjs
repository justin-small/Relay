/*
 * The captions audit's page findings (CAP-18, CAP-19, CAP-38, CAP-40): the real page scripts against a small stand-in for
 * the browser.
 *
 * Run: node --test tests/js/
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import vm from "node:vm";

const source = (file) => readFileSync(new URL("../../app/static/" + file, import.meta.url), "utf8");

class Node_ {
  constructor(tag) {
    Object.assign(this, { tagName: tag.toUpperCase(), childNodes: [], attrs: {}, listeners: {}, className: "", hidden: false, _text: "",
      value: "", id: "", type: "", checked: false, disabled: false, open: false, colSpan: 1, htmlFor: "", href: "", style: {} });
  }
  get nodeType() { return 1; }
  get firstElementChild() { return this.childNodes.find((c) => c.nodeType === 1) || null; }
  get lastChild() { return this.childNodes[this.childNodes.length - 1] || null; }
  appendChild(n) { this.childNodes.push(n); return n; }
  append(...nodes) { nodes.forEach((n) => this.appendChild(typeof n === "string" ? new Text_(n) : n)); }
  replaceChild(n, old) { this.childNodes[this.childNodes.indexOf(old)] = n; return old; }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  addEventListener(type, fn) { this.listeners[type] = fn; }
  contains(n) { return n === this || this.childNodes.some((c) => c.nodeType === 1 && c.contains(n)); }
  get textContent() { return this._text + this.childNodes.map((c) => c.textContent).join(""); }
  set textContent(v) { this._text = String(v); this.childNodes = []; }
  get classList() { return { toggle() {}, add() {}, remove() {} }; }
  all() { return this.childNodes.filter((c) => c.nodeType === 1).flatMap((c) => [c, ...c.all()]); }
}
class Text_ { constructor(t) { this.textContent = String(t); } get nodeType() { return 3; } }

const settle = async () => { for (let i = 0; i < 30; i++) await new Promise(setImmediate); };

function browser(extra = {}) {
  const byId = {};
  const $ = (id) => (byId[id] ||= new Node_("div"));
  const win = {
    document: { createElement: (t) => new Node_(t), createTextNode: (t) => new Text_(t), getElementById: $, hidden: false },
    setTimeout: () => 0, clearTimeout() {}, setInterval: () => 0,
    ...extra,
  };
  win.window = win;
  vm.createContext(win);
  return { $, win, run: (code) => vm.runInContext(code, win) };
}

describe("the session health page", () => {
  // The meter and status painting of admin.js, taken from the script itself.
  function page() {
    const text = source("admin.js");
    const part = text.slice(text.indexOf("const DB_FLOOR"), text.indexOf("/* ---- viewer links"));
    const b = browser();
    b.run(source("relay-ui.js"));
    b.run(`const $ = document.getElementById; let recRunning = false, recTold = '';
      function paintPill() {} function masterText() { return ''; } function paintModulePills() {} function stateClass() { return 'ok'; }
      function ago(ts) { return ts + 's'; } function alertMsg() {} function renderTargets() {} function tickPanelSeen() {}
      function loadRuns() {} function schedStatusChanged() {} function renderBlocklist() {} function targetState() {}
      ${part}
      this.apply = applyStatus;`);
    b.$("meter").appendChild(new Node_("i"));
    return b;
  }
  const session = { name: "<img src=x onerror=alert(1)>", state: "error", error: "<script>bad()</script>", last_delta_ts: 3, reconnects: 1, dropped_audio: 0, cost_usd: 0.5 };
  const audio = { running: true, speaking: false, native_rate: 48000, target_rate: 24000 };

  it("writes a provider's words as text, never as markup", () => {
    const p = page();
    p.win.apply({ sessions: [session], audio, running: true });
    const cells = p.$("sessions").all();
    assert.equal(cells.some((n) => n.tagName === "IMG" || n.tagName === "SCRIPT"), false);
    assert.equal(cells.find((n) => n.tagName === "TD").textContent, session.name);
    assert.ok(p.$("sessions").textContent.includes(session.error));
    assert.ok([p.$("sessions"), ...cells].every((n) => n.innerHTML === undefined));
  });

  it("moves cost, last text and audio state with the meter frame", () => {
    const p = page();
    p.win.apply({ sessions: [session], audio, running: true });
    p.win.apply({ type: "meter", running: true, speaking: true, lost: false, sessions: [{ ...session, error: "", last_delta_ts: 9, cost_usd: 1.25 }] });
    assert.ok(p.$("sessions").textContent.includes("9s"));
    assert.ok(p.$("sessions").textContent.includes("$1.25"));
    assert.equal(p.$("audioState").textContent, "Speaking · 48000 Hz → 24000 Hz");
    p.win.apply({ type: "meter", running: true, lost: true, sessions: [] });
    assert.equal(p.$("audioState").textContent, "Waiting for input");
    assert.equal(p.$("sessions").textContent, "Not started.");
  });
});

describe("a screen's language", () => {
  async function screen(screenLang) {
    const streams = [];
    const feed = new Node_("div");
    Object.assign(feed, { dataset: { stream: "translation", lang: "SPANISH" }, parentNode: null });
    feed.querySelector = () => null;
    feed.getAttribute = () => null;
    feed.closest = () => null;
    feed.matches = () => false;
    const b = browser({
      RELAY: { screen: true, screenLang, screenFont: 0, fontPx: 48, mode: "translation" },
      location: { search: "" }, URLSearchParams, navigator: {}, matchMedia: () => ({ matches: false, addEventListener() {} }),
      localStorage: { getItem: () => null, setItem() {} },
      EventSource: class { constructor(url) { this.url = url; streams.push(this); } close() {} },
      fetch: async () => ({ json: async () => ({ live: [{ target: "SPANISH", iso: "es", label: "Spanish" }] }) }),
    });
    Object.assign(b.win.document, {
      documentElement: Object.assign(new Node_("html"), { style: { setProperty() {} } }), body: new Node_("body"),
      querySelector: () => null, querySelectorAll: (q) => (q === "[data-stream]" ? [feed] : []), addEventListener() {},
      getElementById: () => null,
    });
    b.run(source("relay-ui.js"));
    b.run(source("viewer.js"));
    await settle();
    const push = () => streams[streams.length - 1].onmessage({ data: JSON.stringify({ type: "targets", live: [{ target: "FRENCH", iso: "fr", label: "French" }] }) });
    return { push, last: () => new URL(streams[streams.length - 1].url, "http://x").searchParams.get("lang") };
  }

  it("follows the live set when the server only filled it in", async () => {
    const s = await screen("");
    assert.equal(s.last(), "SPANISH");
    s.push();
    assert.equal(s.last(), "FRENCH");
  });

  it("stays when the address chose it", async () => {
    const s = await screen("SPANISH");
    s.push();
    assert.equal(s.last(), "SPANISH");
  });
});

describe("a building's set-up card", () => {
  const YOUTH = "building:relay:youth";

  async function page() {
    const server = { schedules: [], cue: "" };
    let refuse = false;
    const row = () => ({ ref: YOUTH, name: "Youth Hall", first: false, audio_lane: "2", targets: [], running: false, ...server });
    const b = browser({
      location: { origin: "http://relay" }, addEventListener() {},
      Option: function Option(text, value) { return Object.assign(new Node_("option"), { _text: text, value }); },
      fetch: async (path, init) => {
        const answer = (status, body) => ({ ok: status < 400, status, json: async () => body });
        if (init.method === "PUT") return refuse ? answer(500, { detail: "The settings could not be saved." }) : answer(200, {});
        if (path === "/api/admin/captions/buildings") return answer(200, { several: true, buildings: [row()], schedules: [{ ref: "schedule:a", name: "Sunday" }] });
        return answer(200, { runs: [], cues: [] });
      },
    });
    let poll = () => {};
    b.win.setTimeout = (fn) => { poll = fn; return 0; };
    b.run(source("relay-ui.js"));
    b.run(source("captions-buildings.js"));
    await settle();
    const card = b.$("buildingCaptionsList").all().filter((n) => n.tagName === "DETAILS").pop();
    card.open = true;
    card.listeners.toggle();
    await settle();
    const box = () => card.all().find((n) => n.tagName === "INPUT");
    const tick = async (on) => { box().checked = on; b.win.document.activeElement = box(); box().listeners.change(); await settle(); };
    return { server, box, tick, refuse: () => { refuse = true; }, poll: async () => { poll(); await settle(); }, b };
  }

  it("goes back to the saved value when the server refuses a change", async () => {
    const p = await page();
    p.refuse();
    await p.tick(true);
    assert.equal(p.box().checked, false);
    assert.equal(p.b.$("buildingCaptionsMsg").textContent, "The settings could not be saved.");
  });

  it("follows a change made elsewhere, once no field of it has focus", async () => {
    const p = await page();
    p.b.win.document.activeElement = p.box();
    p.server.schedules = ["schedule:a"];
    await p.poll();
    assert.equal(p.box().checked, false, "not from under the operator's hands");
    p.b.win.document.activeElement = null;
    await p.poll();
    assert.equal(p.box().checked, true);
  });
});
