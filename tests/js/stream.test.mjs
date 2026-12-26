/*
 * The shared event stream (SRV-20) and text question (SRV-23) of relay-ui.js, and the status screen and alert page after
 * a refused connection, against a stand-in EventSource.
 *
 * Run: node --test tests/js/
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import vm from "node:vm";

class Node_ {
  constructor(tag) {
    Object.assign(this, { tagName: tag.toUpperCase(), childNodes: [], listeners: {}, className: "", hidden: false, _text: "",
      value: "", id: "", type: "", htmlFor: "", style: {}, dataset: {} });
    this.classList = { add() {}, remove() {}, toggle() {} };
  }
  get nodeType() { return 1; }
  appendChild(n) { this.childNodes.push(n); return n; }
  replaceChildren(...nodes) { this.childNodes = nodes; }
  setAttribute() {}
  addEventListener(type, fn) { this.listeners[type] = fn; }
  focus() { this.focused = true; }
  select() { this.selected = true; }
  showModal() { this.shown = true; }
  close() { this.listeners.close(); }
  remove() { this.removed = true; }
  get textContent() { return this._text + this.childNodes.map((c) => c.textContent).join(""); }
  set textContent(v) { this._text = String(v); this.childNodes = []; }
  all() { return this.childNodes.filter((c) => c.nodeType === 1).flatMap((c) => [c, ...c.all()]); }
}

// A page with relay-ui.js and the scripts named. Timers are held until fire(); streams are kept in the order made.
function page(...scripts) {
  const byId = {}, streams = [], timers = new Map();
  let serial = 0;
  class EventSource {
    constructor(url) { Object.assign(this, { url, readyState: 0, closed: false }); streams.push(this); }
    close() { this.closed = true; this.readyState = 2; }
    // what the browser does: an HTTP error closes the source for good, a dropped connection leaves it retrying
    refuse() { this.readyState = 2; this.onerror(); }
    drop() { this.readyState = 0; this.onerror(); }
    send(msg) { this.onmessage({ data: JSON.stringify(msg) }); }
  }
  const body = new Node_("body");
  body.dataset.account = "Ann";
  const win = {
    document: {
      body, documentElement: new Node_("html"), createElement: (t) => new Node_(t),
      createTextNode: (t) => ({ nodeType: 3, textContent: String(t) }), getElementById: (id) => (byId[id] ||= new Node_("div")),
    },
    EventSource,
    setTimeout: (f, ms) => { timers.set(++serial, { f, ms }); return serial; },
    clearTimeout: (id) => timers.delete(id),
    setInterval: () => 0,
    localStorage: { getItem: () => null, setItem() {} },
  };
  win.window = win;
  vm.createContext(win);
  for (const file of ["relay-ui.js", ...scripts]) {
    vm.runInContext(readFileSync(new URL("../../app/static/" + file, import.meta.url), "utf8"), win);
  }
  const waits = () => [...timers.values()].map((t) => t.ms);
  const fire = () => { const due = [...timers.values()]; timers.clear(); due.forEach((t) => t.f()); };
  return { ui: win.relayUI, win, streams, waits, fire, $: (id) => win.document.getElementById(id), body };
}

describe("stream", () => {
  it("opens a refused stream again, waiting longer each time up to the limit", () => {
    const p = page();
    p.ui.stream("/s", { wait: 1000, max: 3000 });
    const seen = [];
    for (let i = 0; i < 4; i++) {
      p.streams[i].refuse();
      seen.push(...p.waits());
      p.fire();
    }
    assert.deepEqual(seen, [1000, 2000, 3000, 3000]);
    assert.equal(p.streams.length, 5);
  });

  it("starts the wait over once something is heard", () => {
    const p = page(), got = [];
    p.ui.stream("/s", { wait: 1000, message: (ev) => got.push(ev.data) });
    p.streams[0].refuse(); p.fire();
    p.streams[1].send(1);
    p.streams[1].refuse();
    assert.deepEqual(p.waits(), [1000]);
    assert.deepEqual(got, ["1"]);
  });

  it("leaves a dropped connection to the browser, unless a fresh one is asked for", () => {
    const p = page();
    p.ui.stream("/kept");
    p.streams[0].drop();
    assert.deepEqual([p.waits(), p.streams[0].closed], [[], false]);
    let n = 0;
    p.ui.stream(() => "/fresh?" + ++n, { fresh: true });
    p.streams[1].drop();
    assert.equal(p.streams[1].closed, true);
    p.fire();
    assert.equal(p.streams[2].url, "/fresh?2");
  });

  it("stops when closed, while open or waiting, and when the error handler says so", () => {
    const p = page();
    const open = p.ui.stream("/a");
    open.close();
    assert.equal(p.streams[0].closed, true);
    const waiting = p.ui.stream("/b");
    p.streams[1].refuse();
    assert.equal(waiting.live(), false);
    waiting.close();
    assert.deepEqual(p.waits(), []);
    const told = p.ui.stream("/c", { error: () => false });
    p.streams[2].refuse();
    assert.deepEqual([p.waits(), told.live()], [[], false]);
  });
});

describe("the status screen", () => {
  it("connects again after a refused stream", () => {
    const p = page("status.js");
    p.streams[0].refuse();
    assert.equal(p.$("connText").textContent, "Not hearing from Relay");
    p.fire();
    assert.equal(p.streams.length, 2);
    assert.equal(p.streams[1].url, "/stream?stream=status");
  });

  const status = (more) => ({ type: "status", server_time: Date.now() / 1000, streams: [], on_air: null, running: false, languages: [],
    input: { state: "off" }, viewers: 0, ...more });
  const said = (p) => [p.$("airText").textContent, p.$("airSub").textContent, p.$("airCard").className];

  it("does not guess why no livestream is watched (#1209)", () => {
    const p = page("status.js");
    p.streams[0].send(status());
    assert.deepEqual(said(p), ["Not watched", "No livestream is being monitored", "st-card"]);
  });

  it("calls a stream live only while it hears from Relay (#1209)", () => {
    const p = page("status.js");
    const live = status({ on_air: true, recording: { since: 0 },
      streams: [{ label: "Main", on_air: true, live_since: Date.now() / 1000, health: "ok" }] });
    p.streams[0].send(live);
    assert.deepEqual([said(p)[0], said(p)[2], p.$("streams").childNodes.length], ["On air", "st-card st-live", 1]);
    p.streams[0].drop();
    assert.deepEqual([...said(p), p.$("streams").childNodes.length], ["Unknown", "Not hearing from Relay", "st-card st-warn", 0]);
    p.streams[0].send(live);
    assert.equal(said(p)[0], "On air");
  });
});

describe("the alert page", () => {
  it("connects both of its streams again after a refusal", () => {
    const p = page("alert.js");
    assert.deepEqual(p.streams.map((s) => s.url), ["/stream?stream=alert", "/api/alerts/messages/stream"]);
    p.streams.forEach((s) => s.refuse());
    assert.equal(p.$("statusDot").className, "dot err");
    p.fire();
    assert.deepEqual(p.streams.slice(2).map((s) => s.url), ["/stream?stream=alert", "/api/alerts/messages/stream"]);
    p.streams[2].onopen();
    assert.equal(p.$("statusDot").className, "dot ok");
  });
});

describe("confirm", () => {
  function asked(opts) {
    const p = page();
    // The desktop app replaces window.confirm with one that answers a promise before the operator does.
    p.win.confirm = () => assert.fail("the browser's confirm was used");
    const answer = p.ui.confirm("Delete it?\n\nIt cannot be undone.", opts);
    const box = p.body.childNodes[0];
    const find = (test) => box.all().find(test);
    const button = (name) => find((n) => n.tagName === "BUTTON" && n.textContent === name);
    return { answer, box, text: find((n) => n.tagName === "P"), form: find((n) => n.tagName === "FORM"),
      ok: button("OK"), cancel: button("Cancel") };
  }

  it("waits for OK before answering yes", async () => {
    const q = asked();
    let answered = false;
    q.answer.then(() => { answered = true; });
    await null;
    assert.deepEqual([q.box.tagName, q.box.shown, q.text.textContent, answered], ["DIALOG", true, "Delete it?\n\nIt cannot be undone.", false]);
    assert.deepEqual([q.ok.className, q.ok.focused], ["primary", true]);
    q.form.onsubmit({ preventDefault() {} });
    assert.equal(await q.answer, true);
    assert.equal(q.box.removed, true);
  });

  it("answers no when cancelled or closed with Escape", async () => {
    const cancelled = asked();
    cancelled.cancel.onclick();
    assert.equal(await cancelled.answer, false);
    const escaped = asked();
    escaped.box.close();
    assert.equal(await escaped.answer, false);
  });

  it("marks a destructive question and puts the focus on Cancel", () => {
    const q = asked({ danger: true });
    assert.deepEqual([q.ok.className, q.cancel.focused, q.ok.focused], ["danger", true, undefined]);
  });
});

describe("ask", () => {
  function asked(value) {
    const p = page();
    const answer = p.ui.ask("Name for this room", value);
    const box = p.body.childNodes[0];
    const find = (test) => box.all().find(test);
    return { answer, box, input: find((n) => n.tagName === "INPUT"), form: find((n) => n.tagName === "FORM"),
      cancel: find((n) => n.textContent === "Cancel" && n.tagName === "BUTTON"), label: find((n) => n.tagName === "LABEL") };
  }

  it("shows the question with the present value, and answers what was typed", async () => {
    const q = asked("Nursery");
    assert.deepEqual([q.box.tagName, q.box.shown, q.label.textContent, q.input.value], ["DIALOG", true, "Name for this room", "Nursery"]);
    assert.equal(q.label.htmlFor, q.input.id);
    q.input.value = "Creche";
    q.form.onsubmit({ preventDefault() {} });
    assert.equal(await q.answer, "Creche");
    assert.equal(q.box.removed, true);
  });

  it("answers null when cancelled or closed with Escape", async () => {
    const cancelled = asked();
    cancelled.cancel.onclick();
    assert.equal(await cancelled.answer, null);
    const escaped = asked("x");
    escaped.box.close();
    assert.equal(await escaped.answer, null);
  });
});
