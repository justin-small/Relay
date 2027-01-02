// The OBS pages: a tablet that stops hearing from Relay shows nothing as live, and the admin page neither throws away a
// half-typed form nor shows an old reason or an old preview as current.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const settle = async () => { for (let i = 0; i < 100; i++) await Promise.resolve(); };
const script = (name) => readFileSync(new URL("../../app/modules/obs/static/" + name, import.meta.url), "utf8");

/** Just enough of a DOM tree for these scripts: classes, children, and selectors of classes, tags and `>`. */
function node(tag = "div", cls = "", text = "") {
  const el = {
    tagName: tag.toUpperCase(), className: cls, children: [], parent: null, dataset: {}, style: {}, attrs: {},
    hidden: false, disabled: false, value: "", checked: false, open: false,
    setAttribute: (k, v) => { el.attrs[k] = String(v); if (k === "type") el.type = v; if (k === "class") el.className = v; },
    appendChild: (c) => { c.parent = el; el.children.push(c); return c; },
    insertBefore: (c) => el.appendChild(c),
    replaceWith: (n) => { const at = el.parent.children.indexOf(el); n.parent = el.parent; el.parent.children[at] = n; el.parent = null; },
    querySelectorAll: (sel) => find(el, sel),
    querySelector: (sel) => find(el, sel)[0] || null,
    closest: (sel) => { for (let n = el; n; n = n.parent) if (simple(n, sel)) return n; return null; },
    classList: {
      add: (c) => { if (!has(el, c)) el.className = (el.className + " " + c).trim(); },
      remove: (c) => { el.className = el.className.split(" ").filter((x) => x !== c).join(" "); },
      toggle: (c, on) => (on ? el.classList.add(c) : el.classList.remove(c)),
    },
  };
  let own = text;
  Object.defineProperty(el, "textContent", {
    get: () => own + el.children.map((c) => c.textContent).join(""),
    set: (v) => { own = String(v); el.children = []; },
  });
  return el;
}
const has = (el, c) => el.className.split(" ").includes(c);
function simple(el, sel) {
  const [tag, ...classes] = sel.split(".");
  if (tag.startsWith("#")) return el.id === tag.slice(1);
  return (!tag || el.tagName === tag.toUpperCase()) && classes.every((c) => has(el, c));
}
function matches(el, sel) {
  const parts = sel.trim().split(/\s+/);
  let n = el;
  if (!simple(n, parts.pop())) return false;
  while (parts.length) {
    let part = parts.pop();
    const child = part === ">";
    if (child) part = parts.pop();
    n = n.parent;
    while (!child && n && !simple(n, part)) n = n.parent;
    if (!n || !simple(n, part)) return false;
  }
  return true;
}
function find(root, selectors) {
  const out = [];
  const walk = (el) => el.children.forEach((c) => { if (selectors.split(",").some((s) => matches(c, s))) out.push(c); walk(c); });
  walk(root);
  return out;
}

function sandbox(extra) {
  const ids = new Map();
  const root = node("body");
  const byId = (id) => {
    if (!ids.has(id)) { const e = root.appendChild(node("div")); e.id = id; ids.set(id, e); }
    return ids.get(id);
  };
  const timers = [];
  const document = {
    hidden: false, getElementById: byId, createElement: (t) => node(t), createElementNS: (_, t) => node(t),
    createTextNode: (t) => node("#text", "", t), querySelectorAll: (s) => find(root, s),
  };
  const page = { document, setInterval: (f, ms) => timers.push({ f, ms }), setTimeout: () => 0, ...extra };
  page.window = page;
  vm.createContext(page);
  const tick = async (ms) => { timers.filter((t) => t.ms === ms).forEach((t) => t.f()); await settle(); };
  return { page, $: byId, document, tick };
}

test("the scene tablet shows nothing as live once Relay stops answering", async () => {
  let answer;
  const state = { connected: true, scenes: ["Worship"], program: "Worship", streaming: true, recording: true };
  const ok = async () => ({ ok: true, json: async () => state });
  const p = sandbox({ fetch: () => answer(), relayUI: { say: () => {} } });
  p.$("obsData").textContent = JSON.stringify({ machine: { id: "m1", name: "Stream PC" }, key: "k" });
  answer = ok;
  vm.runInContext(script("screen.js"), p.page);
  await settle();
  assert.equal(p.$("obsLive").hidden, false);
  const lit = () => p.$("obsScenes").children.filter((b) => has(b, "program")).length;
  answer = async () => { throw new Error("gone"); };
  await p.tick(1500);
  await p.tick(1500);
  assert.equal(p.$("obsLive").hidden, false, "two missed polls are not yet news");
  await p.tick(1500);
  assert.deepEqual([p.$("obsLive").hidden, p.$("obsRec").hidden, lit()], [true, true, 0]);
  assert.deepEqual([p.$("obsOff").hidden, p.$("obsOff").textContent], [false, "Relay is not answering"]);
  answer = ok;
  await p.tick(1500);
  assert.deepEqual([p.$("obsLive").hidden, p.$("obsOff").hidden, lit()], [false, true, 1]);
  answer = async () => ({ ok: false, status: 404 });
  for (let i = 0; i < 3; i++) await p.tick(1500);
  assert.equal(p.$("obsOff").textContent, "This link no longer works");
});

function admin() {
  const computer = { id: "m1", name: "Stream PC", host: "10.0.0.5", port: 4455, preview: true, caption_lang: "source", tally: [], audio: [] };
  const lv = { state: "connected", health: "warn", detail: "Pastor mic is muted", scenes: ["Worship"], program: "Worship", version: "33",
    stream: { active: false }, record: { active: false }, replay: {}, history: [], inputs: [], captions_sent: 0,
    minute: { network: 0, encode: 0, render: 0 }, stats: { fps: 30, render_ms: 1, cpu: 1, disk_mb: 90000 } };
  let screen = false, preview = true;
  const api = async (method, path, body) => {
    if (path.startsWith("/api/admin/obs/screen/")) {
      if (method === "PUT") screen = body.on;
      return { on: screen, link: "https://relay/obs/screen" };
    }
    return JSON.parse(JSON.stringify({ machines: [{ ...computer, screen_on: screen, live: lv }], languages: [], alert_buttons: [] }));
  };
  const el = (tag, cls, text) => node(tag, cls || "", text || "");
  const press = new Map();
  const button = (label, run) => { const b = node("button", "", label); b.onclick = run; press.set(label, b); return b; };
  class Picture {
    set src(v) { this.url = v; this.naturalWidth = 16; this.onload(); }
    get src() { return this.url; }
  }
  const relayUI = { can: () => true, api, el, buttons: () => button, confirm: async () => true, buildingPicker: () => {}, buildingTag: () => {},
    pill: (t, c) => node("span", "spill " + c, t), link: (t) => node("a", "", t), field: (label, c) => { const l = node("label", "", label); l.appendChild(c); return l; } };
  const p = sandbox({
    relayUI, Image: Picture, URL: { createObjectURL: () => "blob:1", revokeObjectURL: () => {} },
    fetch: async () => ({ ok: preview, blob: async () => ({}), json: async () => ({ audio: [] }) }),
  });
  p.page.RelayAdmin = { $: p.$ };
  p.$("page-obs").offsetParent = {};
  vm.runInContext(script("obs.js"), p.page);
  return { ...p, lv, press, offline: () => { preview = false; } };
}

test("turning the scene screen on keeps a half-typed computer", async () => {
  const p = admin();
  await settle();
  const address = () => p.$("obsMachines").querySelectorAll("input").find((i) => i.attrs.placeholder === "192.168.1.60");
  address().value = "10.0.0.99";
  address().oninput();
  p.press.get("Turn screen on").onclick();
  await settle();
  assert.ok(p.press.has("New link"), "the screen's own controls are drawn again");
  assert.equal(address().value, "10.0.0.99");
  p.press.get("New link").onclick();
  await settle();
  await p.tick(2000);
  assert.equal(address().value, "10.0.0.99");
});

test("bitrate appears with its first sample and reports the observed peak", async () => {
  const p = admin();
  await settle();
  const chart = () => p.$("obsMachines").querySelector(".obschart");
  assert.equal(chart(), null);
  p.lv.history.push([0, 120, 0, 0]);
  await p.tick(2000);
  assert.ok(chart().querySelector("rect"));
  assert.equal(chart().textContent, "120 kb/s now");
  p.lv.history.push([60, 90, 0, 0]);
  await p.tick(2000);
  assert.match(chart().textContent, /90 kb\/s now, peak 120 kb\/s/);
});

test("a new reason replaces the old one, and a preview that stops is marked", async () => {
  const p = admin();
  await settle();
  const why = () => p.$("obsMachines").querySelector(".obsstatus > p.note").textContent;
  assert.equal(why(), "Pastor mic is muted");
  p.lv.detail = "2.0% of frames dropped";
  await p.tick(2000);
  assert.equal(why(), "2.0% of frames dropped");
  const mark = () => p.$("obsMachines").querySelector(".obsstale");
  await p.tick(1000);
  assert.equal(mark().hidden, true);
  p.offline();
  await p.tick(1000);
  assert.equal(mark().hidden, false);
});
