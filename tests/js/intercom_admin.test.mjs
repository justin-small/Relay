/*
 * The comms admin pages' own scripts against a small stand-in for the browser: what the audit found them losing,
 * hiding or wiping (COM-14, 15, 17, 18, 19, 28, 37, 38).
 *
 * Run: node --test tests/js/
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import vm from "node:vm";

class Node_ {
  constructor(tag) {
    this.tagName = tag.toUpperCase(); this.childNodes = []; this.attrs = {}; this.listeners = {}; this.dataset = {}; this.style = {};
    this.className = ""; this.hidden = false; this.disabled = false; this.checked = false; this.type = ""; this.min = ""; this.max = "";
    this.step = ""; this.maxLength = 0; this.rows = 0; this.id = ""; this.htmlFor = ""; this.placeholder = ""; this.inputMode = "";
    this.autocomplete = ""; this.page = { hidden: false }; this._text = ""; this._value = "";
    if (tag === "table") this.tBodies = [new Node_("tbody")];
  }
  get nodeType() { return 1; }
  get children() { return this.childNodes.filter((c) => c.nodeType === 1); }
  get firstChild() { return this.childNodes[0] || null; }
  appendChild(n) { this.childNodes.push(n); n.parent = this; return n; }
  append(...nodes) { nodes.forEach((n) => this.appendChild(typeof n === "string" ? new Text_(n) : n)); }
  prepend(n) { this.childNodes.unshift(n); n.parent = this; }
  replaceChildren(...nodes) { this.childNodes = []; this.append(...nodes); }
  remove() {}
  setAttribute(k, v) { this.attrs[k] = String(v); }
  hasAttribute(k) { return k in this.attrs; }
  addEventListener(name, f) { (this.listeners[name] ||= []).push(f); }
  fire(name) { return Promise.all((this.listeners[name] || []).map((f) => f({ preventDefault() {} }))); }
  click() { return this.onclick ? this.onclick() : this.fire("click"); }
  closest() { return this.page; }
  contains(n) { return n === this || this.all().includes(n); }
  get textContent() { return this._text + this.childNodes.map((c) => c.textContent).join(""); }
  set textContent(v) { this._text = String(v); this.childNodes = []; }
  get classList() { return { toggle() {}, add() {}, remove() {} }; }
  all() { return this.children.flatMap((c) => [c, ...c.all()]); }
  // A select takes only a value one of its options has, as a browser does.
  get value() { return this._value; }
  set value(v) { this._value = this.tagName !== "SELECT" || this.options.some((o) => o.value === String(v)) ? String(v) : ""; }
  get options() { return this.all().filter((o) => o.tagName === "OPTION"); }
  querySelectorAll(q) {
    const tags = q.split(",").map((t) => t.trim().split("[")[0].toUpperCase());
    return this.all().filter((n) => tags.includes(n.tagName) && (!q.includes("[data-key]") || "key" in n.dataset));
  }
  querySelector() { return null; }
}
class Text_ { constructor(t) { this.textContent = t; } get nodeType() { return 3; } }

const settle = async () => { for (let i = 0; i < 30; i++) await new Promise(setImmediate); };

/** A module's admin script after relay-ui.js, with `answer(method, path)` standing in for the server. */
async function open(script, answer, { tables = [], admin = {}, extra = {} } = {}) {
  const byId = {};
  const $ = (id) => (byId[id] ||= new Node_(tables.includes(id) ? "table" : "div"));
  const call = async (method, path) => {
    const [status, body] = await answer(method, path);
    if (status >= 400) throw new Error(body.error);
    return body;
  };
  const document = new Node_("document");
  Object.assign(document, { createElement: (t) => new Node_(t), createTextNode: (t) => new Text_(t), getElementById: $, activeElement: null, body: new Node_("body") });
  const win = {
    document,
    fetch: async (path, init) => {
      const [status, body] = await answer(init.method, path);
      return { ok: status < 400, status, json: async () => body };
    },
    RelayAdmin: {
      $, okMsg() {}, agoText: () => "", panelHooks: {},
      api: (path, init) => call(init?.method || "GET", path),
      post: (path) => call("POST", path),
      ...admin,
    },
    setTimeout: () => 0, clearTimeout() {}, setInterval: () => 0, clearInterval() {}, addEventListener() {},
    ...extra,
  };
  win.window = win;
  vm.createContext(win);
  for (const file of ["../../app/static/relay-ui.js", script]) vm.runInContext(readFileSync(new URL(file, import.meta.url), "utf8"), win);
  await settle();
  const all = (id) => $(id).all().concat(($(id).tBodies || []).flatMap((b) => b.all()));
  const configured = async () => { await document.fire("relay:config"); await settle(); };
  return { $, document, all, configured };
}

describe("the intercom's health section", () => {
  const view = { cards: [], state: "ok", log_days: 7, labels: { loss_warn_pct: "Loss" }, thresholds: { loss_warn_pct: 3 }, defaults: { loss_warn_pct: 2 } };
  const health = (more = false) => open("../../app/modules/intercom/static/health.js", async (method, path) => (
    path.includes("/events") ? [200, { events: [], more }] : [200, view]));

  it("keeps the thresholds on screen after saving them", async () => {
    const p = await health();
    await p.$("icThSave").click();
    await settle();
    assert.deepEqual(p.all("icTh").filter((n) => n.tagName === "INPUT").map((n) => n.value), ["3"]);
    assert.equal(p.$("icHealthErr").textContent, "");
  });

  it("says how long the log is kept, and when the list is cut", async () => {
    const p = await health(true);
    assert.equal(p.$("icLogDays").textContent, "7");
    assert.equal(p.$("icEventsMore").hidden, false);
    assert.equal((await health(false)).$("icEventsMore").hidden, true);
  });
});

describe("the intercom's admin page", () => {
  const answer = async (method, path) => {
    if (method === "PUT") return [400, { error: "Too long." }];
    if (path.endsWith("/production/plan")) return [200, { label: "Easter" }];
    if (path.endsWith("/production")) return [200, { label: "Saved name", plan_available: true }];
    if (path.endsWith("/phones")) return [200, { phones: [] }];
    if (path.endsWith("/channels")) return [200, { channels: [] }];
    return [200, { state: "off", log: [], ports: {}, version: "1", node_ip: "" }];
  };
  const page = () => open("../../app/modules/intercom/static/intercom.js", answer);

  it("keeps the plan's name through the next refresh, until it is saved", async () => {
    const p = await page();
    await p.configured();
    assert.equal(p.$("icLabel").value, "Saved name");
    await p.$("icLabelPlan").click();
    await p.configured();
    assert.equal(p.$("icLabel").value, "Easter");
  });

  for (const [where, hidden, box] of [["the phones page", false, "icPhonesErr"], ["the intercom page", true, "icErr"]]) {
    it(`writes an error on ${where} while that is the one showing`, async () => {
      const p = await page();
      p.$("icPhonesErr").page = { hidden };
      await p.$("icLabelSave").click();
      await settle();
      assert.equal(p.$(box).textContent, "Too long.");
    });
  }
});

describe("the live page", () => {
  it("offers no Sign out for a caption panel, which has no sign-in to end", async () => {
    let stream;
    class EventSource { constructor() { stream = this; this.readyState = 1; } addEventListener(n, f) { this["on" + n] = f; } close() {} }
    const p = await open("../../app/modules/intercom/static/live.js", async () => [200, {}], { extra: { EventSource } });
    const person = { talking: [], listening: [], user_muted: false, loss_pct: null, jitter_ms: null, priority: 5, role: "", where: "Local" };
    stream.onmessage({ data: JSON.stringify({ connected_count: 2, label: "", muted_all: false, channels: [], connected: [
      { ...person, user: "Ada", phone: "iPhone", device_id: 1, user_id: 1, panel: false },
      { ...person, user: "Booth", phone: "Caption panel", device_id: 2, user_id: 2, panel: true },
    ] }) });
    const rows = p.$("icLiveCon").children.map((tr) => tr.all().filter((n) => n.tagName === "BUTTON").map((b) => b.textContent));
    assert.deepEqual(rows, [["Mute", "Sign out"], ["Mute"]]);
  });
});

describe("the remote crew page", () => {
  it("keeps what is chosen in Add feed when it reads the server again", async () => {
    const view = { channels: [{ id: 1, name: "Main" }, { id: 2, name: "Cameras" }], main_lanes: [{ lane: 1 }, { lane: 2 }], feeds: [], people: [], sessions: [] };
    const p = await open("../../app/modules/intercom_remote/static/remote.js", async () => [200, view], { tables: ["irPeople", "irSessions", "irFeeds", "irMixOut"] });
    await p.configured();
    const chosen = () => p.all("irFeedAdd").filter((n) => n.tagName === "SELECT" || n.tagName === "INPUT");
    const [channel, lane, gain] = chosen();
    channel.value = 2; lane.value = 2; gain.value = -6;
    await p.configured();
    assert.deepEqual(chosen().map((n) => n.value), ["2", "2", "-6"]);
    view.channels.push({ id: 3, name: "Band" });      // a new channel does draw it again, with the choices kept
    await p.configured();
    assert.deepEqual(chosen().map((n) => n.value), ["2", "2", "-6"]);
    assert.equal(chosen()[0].options.length, 3);
  });
});

describe("the talkback page", () => {
  const settings = { id: "talkback", name: "Talkback", lane: 3, backend: "", source_language: "", follow: false, lead_min: 15, stop_min: 0 };
  const billed = { audio_s: 0, cost_usd: null };
  const state = (session) => ({
    now: 0, bus_running: true, lanes: [], languages: [], backends: [{ id: "a", label: "A", available: true }], pin_set: false, alerts: [], hits: [],
    choices: { buttons: [], messages: [], actions: [] }, totals: { ...billed, lanes: 1 }, limits: { max_sessions: 4, max_lanes: 4, running: 1, cost_per_hour: null },
    roster: { people: [], problem: null, fingerprint: { enabled: false, detail: "" } },
    talk_lanes: [{ id: "talkback", name: "Talkback", settings, lines: [], speakers: [], members: [], pin_set: false, schedule: null,
      status: { running: true, error: null, lane: 3, started_at: null, backend: null, billed, main_billed: billed, partial: "", session } }],
  });
  const page = (session) => open("../../app/modules/talkback/static/talkback.js", async (method, path) => (
    path === "/api/admin/talkback" ? [200, state(session)] : [200, {}]));
  const words = (p) => p.all("tbLanes").map((n) => n.textContent);

  it("does not call a lane listening while its transcription is reconnecting", async () => {
    const p = await page({ state: "reconnecting", error: "The key was refused." });
    assert.equal(p.$("tbSum").textContent, "problem");
    assert.ok(words(p).includes("problem"));
    assert.ok(words(p).includes("Not hearing anything: The key was refused."));
  });

  it("says listening once it is connected", async () => {
    const p = await page({ state: "connected", error: null });
    assert.equal(p.$("tbSum").textContent, "listening on 1 of 1");
    assert.ok(words(p).includes("listening"));
  });
});
