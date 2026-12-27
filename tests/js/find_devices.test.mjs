/*
 * Find devices on the network discovery page: the list in its groups, adding with what only the operator knows, choosing another
 * kind, and the other ranges. The real page script against a small stand-in for the browser.
 *
 * Run: node --test tests/js/
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { it } from "node:test";
import vm from "node:vm";

class Node_ {
  constructor(tag) { Object.assign(this, { tagName: tag.toUpperCase(), childNodes: [], attrs: {}, dataset: {}, style: {}, on: {}, className: "", hidden: false, _text: "", value: "", type: "", id: "", disabled: false }); }
  get nodeType() { return 1; }
  appendChild(n) { this.childNodes.push(n); return n; }
  append(...nodes) { nodes.forEach((n) => this.appendChild(typeof n === "object" ? n : new Text_(n))); }
  replaceChildren(...nodes) { this.childNodes = []; this._text = ""; this.append(...nodes); }
  after(n) { this.said = n; }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  getAttribute(k) { return this.attrs[k] ?? null; }
  removeAttribute(k) { delete this.attrs[k]; }
  addEventListener(type, fn) { (this.on[type] ||= []).push(fn); }
  closest() { return null; }
  scrollIntoView() {}
  focus() {}
  click() { (this.onclick ? [this.onclick] : this.on.click || []).forEach((fn) => fn.call(this, { target: this, preventDefault() {} })); }
  get classList() { return { add() {}, remove() {}, toggle() {}, contains: (c) => this.className.split(" ").includes(c) }; }
  get textContent() { return this._text + this.childNodes.map((c) => c.textContent).join(""); }
  set textContent(v) { this._text = String(v); this.childNodes = []; }
  all(test) { return (test(this) ? [this] : []).concat(...this.childNodes.map((c) => c.all?.(test) || [])); }
}
class Text_ { constructor(t) { this.textContent = String(t); } get nodeType() { return 3; } }

const settle = async () => { for (let i = 0; i < 20; i++) await new Promise(setImmediate); };

const PIN = { id: "password", label: "Password", secret: true, required: true, choices: [], value: "" };
const kind = (module, sign, what, over = {}) => ({
  module, module_name: module.toUpperCase(), module_on: true, sign, what, model: "", sure: 0, level: "unknown", why: [], setup: "add", note: "", fields: [], added: false, ...over,
});
const device = (ip, name, what, level, matches) => ({ ip, mac: "", maker: "", here: false, name, what, sure: 0, level, matches });
const view = (over = {}) => ({
  running: false, stage: "", ended: 1, looked: ["10.0.0.0/24"], asked: 254, left_out: 0, problem: "", ranges: ["10.0.2.0/24"], devices: [],
  kinds: [kind("obs", "obs", "OBS Studio"), kind("ups", "ups", "UPS")], ...over,
});

function open(first) {
  const byId = {}, sent = [], timers = [];
  const page = { answer: first, status: 200, sent, timers };
  const $ = (id) => (byId[id] ||= new Node_("div"));
  const win = {
    document: { createElement: (t) => new Node_(t), createTextNode: (t) => new Text_(t), getElementById: (id) => (id.endsWith("-error") ? null : $(id)), querySelectorAll: () => [], hidden: false },
    fetch: async (url, opts) => {
      if (opts.method !== "GET") sent.push([opts.method, url, JSON.parse(opts.body)]);
      return { ok: page.status === 200, status: page.status, json: async () => page.answer };
    },
    RelayAdmin: { $ }, setTimeout: (fn) => { timers.push(fn); return timers.length; }, clearTimeout() {}, setInterval: () => 0, addEventListener() {},
  };
  win.window = win;
  vm.createContext(win);
  const load = (file) => vm.runInContext(readFileSync(new URL("../../app/" + file, import.meta.url), "utf8"), win);
  load("static/relay-ui.js");
  Object.assign(win.relayUI, { can: () => true });
  load("modules/network_discovery/static/find_devices.js");
  const list = $("ndfList");
  const button = (text, n = 0) => list.all((x) => x.tagName === "BUTTON" && x.textContent === text)[n];
  return Object.assign(page, { $, list, button, inputs: (tag) => list.all((x) => x.tagName === tag) });
}

const API = "/api/admin/discovery/devices";

it("looks, then lists what can be added first", async () => {
  const p = open(view({ ended: null, looked: [] }));
  await settle();
  assert.equal(p.list.textContent, "", "nothing before the first press");
  p.answer = view({ running: true, stage: "Listening for devices" });
  p.$("ndfGo").click();
  await settle();
  assert.deepEqual([p.sent.at(-1), p.$("ndfGo").disabled, p.$("ndfStage").textContent], [["POST", API + "/find", {}], true, "Listening for devices…"]);

  p.answer = view({ devices: [
    device("10.0.0.2", "", "Printer", "sure", [kind("", "", "Printer", { setup: "listed", why: ["announces _ipp._tcp"] })]),
    device("10.0.0.3", "Booth", "OBS Studio", "sure", [kind("obs", "obs", "OBS Studio", { level: "sure" })]),
    device("10.0.0.4", "Rack", "UPS", "sure", [kind("ups", "ups", "UPS", { level: "sure", added: true })]),
  ] });
  p.timers.at(-1)();
  await settle();
  assert.match(p.list.textContent, /^Ready to add \(1\)Booth.*Add to OBS.*Already in Relay \(1\)Rack.*In UPS.*Everything else \(1\)Printer.*Because: announces _ipp\._tcp/);
  assert.match(p.$("ndfStage").textContent, /^3 devices found/);
  assert.equal(p.$("ndfGo").disabled, false);
});

it("adds a device once what it needs is filled in", async () => {
  const p = open(view({ devices: [device("10.0.0.3", "Booth", "OBS Studio", "sure", [kind("obs", "obs", "OBS Studio", { level: "sure", module_on: false, fields: [PIN] })])] }));
  await settle();
  p.button("Add to OBS").click();
  assert.match(p.list.textContent, /This also switches OBS on\./);
  p.button("Add").click();
  await settle();
  assert.equal(p.sent.length, 0, "it is asked for first");
  const password = p.inputs("INPUT").find((i) => i.type === "password");
  assert.equal(password.said.textContent, "Fill this in.");
  password.value = "sesame";
  p.status = 400;
  p.answer = { detail: "That list is full." };
  p.button("Add").click();
  await settle();
  assert.deepEqual([p.$("ndfErr").textContent, password.value], ["That list is full.", "sesame"], "a refusal keeps the form");
  p.status = 200;
  p.answer = { ...view(), said: "Added to OBS." };
  p.button("Add").click();
  await settle();
  assert.deepEqual(p.sent.at(-1), ["POST", API + "/add", { ip: "10.0.0.3", module: "obs", sign: "obs", name: "Booth", fields: { password: "sesame" } }]);
  assert.equal(p.$("ndfStage").textContent, "Added to OBS.");
});

it("adds a device as something else, or switches a module on", async () => {
  const p = open(view({ devices: [
    device("10.0.0.5", "", "Unknown device", "unknown", []),
    device("10.0.0.6", "Rio", "Dante audio device", "sure", [kind("dante", "device", "Dante audio device", { level: "sure", setup: "switch_on", module_on: false })]),
  ] }));
  await settle();
  p.button("Choose what it is").click();
  p.button("Add").click();
  await settle();
  const pick = p.inputs("SELECT")[0];
  assert.deepEqual([p.sent.length, pick.said.textContent], [0, "Choose what the device is."]);
  pick.value = "ups ups";
  pick.onchange();
  p.button("Add").click();
  await settle();
  assert.deepEqual(p.sent.at(-1)[2], { ip: "10.0.0.5", module: "ups", sign: "ups", name: "", fields: {} });
  p.button("Switch on DANTE").click();
  await settle();
  assert.deepEqual(p.sent.at(-1)[2], { ip: "10.0.0.6", module: "dante", sign: "device", name: "Rio", fields: {} });
});

it("adds and removes other ranges", async () => {
  const p = open(view());
  await settle();
  p.$("ndfRange").value = "10.0.3.10-60, 10.0.2.0/24";
  p.$("ndfAddRange").click();
  await settle();
  assert.deepEqual(p.sent.at(-1), ["PUT", API + "/ranges", { ranges: ["10.0.2.0/24", "10.0.3.10-60"] }], "one that is there is not sent twice");
  p.$("ndfRanges").all((x) => x.tagName === "BUTTON")[0].click();
  await settle();
  assert.deepEqual(p.sent.at(-1)[2], { ranges: [] });
});
