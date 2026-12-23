/*
 * The show audit findings SHOW-16, 26, 29, 30 and 31: the real page scripts against a small stand-in for the browser.
 *
 * Run: node --test tests/js/
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import vm from "node:vm";

class Node_ {
  constructor(tag) {
    Object.assign(this, { tagName: tag.toUpperCase(), childNodes: [], className: "", hidden: false, _text: "", value: "",
      defaultValue: "", type: "", disabled: false, on: {}, attrs: {}, dataset: {}, style: {} });
  }
  get nodeType() { return 1; }
  get children() { return this.childNodes; }
  get options() { return this.childNodes; }
  appendChild(n) { this.childNodes.push(n); return n; }
  append(...nodes) { nodes.forEach((n) => this.appendChild(typeof n === "string" ? Object.assign(new Node_("#"), { _text: n }) : n)); }
  replaceChildren(...nodes) { this.childNodes = []; this.append(...nodes); }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  addEventListener(type, fn) { this.on[type] = fn; }
  querySelector(sel) { return this.all().find((n) => "." + n.className === sel) || null; }
  get textContent() { return this._text + this.childNodes.map((c) => c.textContent).join(""); }
  set textContent(v) { this._text = String(v); this.childNodes = []; }
  contains(n) { return n === this || this.childNodes.some((c) => c.contains(n)); }
  all() { return this.childNodes.flatMap((c) => [c, ...c.all()]); }
}

const settle = async () => { for (let i = 0; i < 20; i++) await new Promise(setImmediate); };
const source = (path) => readFileSync(new URL("../../app/static/" + path, import.meta.url), "utf8");

/** A window holding the elements asked for by id, with timers that run only when `tick()` says so. */
function browser(extra) {
  const byId = {}, timers = [];
  const $ = (id) => (byId[id] ||= new Node_("div"));
  const win = {
    document: { createElement: (t) => new Node_(t), createElementNS: (_, t) => new Node_(t), getElementById: $,
      body: new Node_("body"), activeElement: null, hidden: false },
    setTimeout: (fn, ms) => timers.push({ fn, ms }), clearTimeout: (id) => { if (timers[id - 1]) timers[id - 1].fn = null; },
    setInterval: (fn, ms) => timers.push({ fn, ms, every: true }), addEventListener: (type, fn) => { (win.on ||= {})[type] = fn; },
    location: { hash: "" }, innerWidth: 1920, innerHeight: 1080, URLSearchParams, ...extra,
  };
  win.window = win;
  vm.createContext(win);
  /** Runs the waiting one-off timers, or those of one delay. */
  const tick = (ms) => timers.forEach((t) => {
    if (!t.fn || (ms === undefined ? t.every : t.ms !== ms)) return;
    const fn = t.fn;
    if (!t.every) t.fn = null;
    fn();
  });
  return { win, $, tick, run: (path) => vm.runInContext(source(path), win) };
}

const el = (tag, cls, text) => Object.assign(new Node_(tag), { className: cls || "", _text: text === undefined ? "" : String(text) });
const button = (label, fn) => Object.assign(el("button", "", label), { onclick: fn });

describe("the audit log while a slow load runs (SHOW-30)", () => {
  it("asks again for the new filter and draws only that answer", async () => {
    const asked = [];
    const entry = (id, summary) => ({ id, at: "2027-01-01T00:00:00Z", action: "x", summary });
    const b = browser({ Option: class { constructor(text, value) { return Object.assign(el("option", "", text), { value }); } } });
    b.win.RelayAdmin = { el, alertMsg() {}, api: (path) => new Promise((done) => asked.push({ path, done })) };
    b.win.location.hash = "#audit";
    b.run("audit.js");
    b.$("auditKind").value = "users";
    b.$("auditKind").on.change();
    assert.equal(asked.length, 2);
    const body = (s) => ({ people: [], kinds: [], keep_days: 90, more: false, entries: [entry(1, s)] });
    asked[1].done(body("the new filter"));
    asked[0].done(body("the old filter"));
    await settle();
    assert.match(b.$("auditList").textContent, /the new filter/);
    assert.doesNotMatch(b.$("auditList").textContent, /the old filter/);
  });
});

describe("renaming a channel on the device (SHOW-31)", () => {
  const channel = { id: 1, name: "Old", shown: "Old", kind: "audio", ends: [], can_device: true };

  it("keeps the pressed button until the click has happened", async () => {
    const b = browser();
    const posts = [];
    b.win.relayUI = { el, button, can: () => true, shown: () => true, note: () => () => {},
      api: async (method, path, body) => { if (method === "POST") posts.push({ path, body }); return { channels: [channel] }; } };
    b.run("network_channels.js");
    await settle();
    const rows = b.$("nmChanRows");
    const name = rows.all().find((n) => n.tagName === "INPUT");
    const rename = rows.all().find((n) => n.textContent === "Rename on the device");
    name.value = "Lectern";
    rows.on.pointerdown();
    name.on.change();               // leaving the box saves Relay's name before the button is released
    await settle();
    assert.ok(rows.contains(rename), "the table was redrawn under the pointer");
    await rename.onclick();
    b.win.on.pointerup();
    b.tick();
    assert.equal(JSON.stringify(posts.at(-1).body), '{"name":"Lectern","device":true}');
    assert.ok(!rows.contains(rename), "drawn again afterwards");
  });
});

describe("the sign-in card when a request fails (SHOW-26)", () => {
  it("keeps what it showed and goes on looking", async () => {
    let answer = async () => ({ state: "waiting", service: "YouTube", code: "ABCD" });
    const b = browser();
    b.win.RelayAdmin = { el, api: () => answer(), post: () => answer() };
    b.win.relayCan = () => true;
    b.win.document.createTextNode = (t) => el("#", "", t);
    b.run("oauth.js");
    const box = el("div");
    b.win.RelayOAuth.mount(box, "/x");
    await settle();
    answer = async () => { throw new Error("Relay did not answer."); };
    b.tick(3000);
    await settle();
    assert.match(box.textContent, /Waiting for you.*ABCD.*Relay did not answer\./);
    answer = async () => ({ state: "connected", service: "YouTube", account: "Grace" });
    b.win.relayUI = { kv: (dl, k, v) => dl.append(k, String(v)) };
    b.tick(3000);
    await settle();
    assert.match(box.textContent, /Connected.*Grace/);
  });
});

describe("a rundown screen that loses Relay (SHOW-29)", () => {
  it("says so instead of showing the old plan, until a message comes", () => {
    const b = browser();
    let feed;
    b.win.relayUI = { el, stream: (_, opts) => { feed = opts; } };
    b.win.document.body.dataset = { view: "side" };
    b.run("rundown.js");
    const now = Date.now() / 1000;
    const data = () => feed.message({ data: JSON.stringify({ type: "rundown", now, plan: {}, items: [], mics: [], header: {} }) });
    b.$("ruler").clientHeight = 500;
    data();
    assert.equal(b.$("body").hidden, false);
    feed.error(false);
    b.tick(5000);
    b.tick(15000);                  // the periodic redraw must not bring the plan back
    assert.match(b.$("msg").textContent, /Connection to Relay lost/);
    assert.equal(b.$("body").hidden, true);
    data();
    assert.equal(b.$("body").hidden, false);
  });
});

describe("a board screen that loses Relay (SHOW-16)", () => {
  it("reports lost after ten seconds without an answer, and gone on a 404", async () => {
    let clock = 0, reply = async () => ({ ok: true, status: 200, json: async () => ({}) });
    const seen = [];
    const b = browser({ fetch: () => reply(), Date: { now: () => clock } });
    b.win.relayUI = {};
    b.run("board-live.js");
    b.win.RelayBoardLive.start({ base: "/board/x", items: () => [], apply() {}, onHealth: (s) => seen.push(s) });
    await settle();
    reply = async () => { throw new Error("down"); };
    for (clock = 3000; clock <= 12000; clock += 3000) { b.tick(3000); await settle(); }
    assert.deepEqual(seen, ["lost"]);
    reply = async () => ({ ok: false, status: 404 });
    b.tick(3000);
    await settle();
    assert.deepEqual(seen, ["lost", "gone"]);
  });
});
