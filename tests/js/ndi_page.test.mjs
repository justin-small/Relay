/*
 * A live update must not wipe what an operator has changed and not saved on the NDI page (VID-06): the real page scripts
 * against a small stand-in for the browser, with no field focused (as after a click on a checkbox in Safari).
 *
 * Run: node --test tests/js/
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import vm from "node:vm";

class Node_ {
  constructor(tag) { this.tagName = tag.toUpperCase(); this.childNodes = []; this.attrs = {}; this.dataset = {}; this.style = {}; this.on = {}; this.className = ""; this.hidden = false; this._text = ""; this.value = ""; this.type = ""; this.checked = false; }  // relayUI.el sets only properties a node has
  get nodeType() { return 1; }
  get children() { return this.childNodes.filter((c) => c.nodeType === 1); }
  appendChild(n) { this.childNodes.push(n); n.parent = this; return n; }
  append(...nodes) { nodes.forEach((n) => this.appendChild(n)); }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  addEventListener(type, fn) { (this.on[type] ||= []).push(fn); }
  /** As a browser does: the event runs on this element and then on each one around it. */
  fire(type) { for (let n = this; n; n = n.parent) (n.on[type] || []).forEach((fn) => fn({ target: this })); }
  contains(n) { return !!n && (n === this || this.children.some((c) => c.contains(n))); }
  getClientRects() { return []; }
  get textContent() { return this._text + this.childNodes.map((c) => c.textContent).join(""); }
  set textContent(v) { this._text = String(v); this.childNodes = []; }
  get classList() { return { add() {}, remove() {}, toggle() {}, contains: (c) => this.className.split(" ").includes(c) }; }
  all() { return this.children.flatMap((c) => [c, ...c.all()]); }
  querySelectorAll(q) {
    if (q === "input[type=checkbox]") return this.all().filter((n) => n.tagName === "INPUT" && n.type === "checkbox");
    if (q.startsWith(".")) return this.all().filter((n) => n.className.split(" ").includes(q.slice(1)));
    if (q.startsWith("[")) return [];
    return this.all().filter((n) => n.tagName === q.toUpperCase());
  }
  querySelector(q) { return this.querySelectorAll(q)[0] || null; }
}
class Text_ { constructor(t) { this.textContent = t; } get nodeType() { return 3; } }

const settle = async () => { for (let i = 0; i < 20; i++) await new Promise(setImmediate); };

const state = (version, over = {}) => ({
  version, available: true, running: true, scanning: false, restart_needed: false, via_server: 0, servers: [], schedules: [], pages: [],
  sources: [{ name: "PC (Cam)", source: "Cam", machine: "PC", online: true, width: 0 }],
  router: { routes: [], salvos: [] },
  watch: { on: false, auto: false, sound: false, hold: 10, schedule: "", sources: [], active: [], relied: [] },
  bridge: [{ id: "b", name: "East", role: "join", address: "10.0.0.9", port: 5990 }],
  settings: { groups: [], extra_ips: [], servers: [], mdns: true, view_fps: 15, view_quality: 70, view_width: 1280, view_max: 4, out_fps: 30, out_size: "1280x720", tally: {}, multiviews: [], panel_video: [] },
  ...over,
});

/** The NDI page after relay-ui.js; a save answers the state it was given. */
function page() {
  const byId = {};
  const $ = (id) => (byId[id] ||= new Node_("div"));
  $("ndiTable").appendChild(new Node_("tbody"));
  for (const id of ["ndiWatchOn", "ndiWatchHold", "ndiWatchSave"]) $("ndiWatch").appendChild($(id));
  const listeners = [];
  const sent = [];
  let version = 1;
  const win = {
    document: { createElement: (t) => new Node_(t), createTextNode: (t) => new Text_(t), getElementById: $, querySelectorAll: () => [], activeElement: null, hidden: false },
    fetch: async (path, init) => {
      if (init.method === "GET") return new Promise(() => {});      // updates are delivered by the test
      sent.push({ path, body: JSON.parse(init.body) });
      return { ok: true, status: 200, json: async () => state(++version) };
    },
    RelayAdmin: { $, okMsg() {} },
    setTimeout: () => 0, clearTimeout() {}, setInterval: () => 0,
    Event: class { constructor(type) { this.type = type; } },
    addEventListener: (type, fn) => listeners.push([type, fn]),
    dispatchEvent: (e) => listeners.filter(([t]) => t === e.type).forEach(([, fn]) => fn(e)),
  };
  win.window = win;
  vm.createContext(win);
  const load = (file) => vm.runInContext(readFileSync(new URL("../../app/" + file, import.meta.url), "utf8"), win);
  load("static/relay-ui.js");
  Object.assign(win.relayUI, { can: () => true, buildingTag() {}, buildingPicker() {}, routeEditor: () => ({ reload() {} }) });
  for (const f of ["ndi", "ndi-router", "ndi-watch", "ndi-panels", "ndi-bridge"]) load(`modules/ndi/static/${f}.js`);
  const deliver = (over) => win.RelayNdi.draw(state(++version, over));
  deliver();
  return { $, sent, deliver };
}

/** The operator changes a field and moves on; `event` is what the browser then fires. */
function change(node, to, event = "input") {
  if (typeof to === "boolean") node.checked = to; else node.value = to;
  node.fire(event);
}

const update = { sources: [{ name: "PC (Cam)", source: "Cam", machine: "PC", online: false, width: 0 }] };

describe("the NDI page while its state keeps changing", () => {
  it("leaves unsaved search and picture settings alone", () => {
    const p = page();
    change(p.$("ndiServers"), "10.0.0.5");
    change(p.$("ndiMdns"), false, "change");
    change(p.$("ndiFps"), "20");
    change(p.$("ndiOutFps"), "10");
    p.deliver(update);
    assert.deepEqual([p.$("ndiServers").value, p.$("ndiMdns").checked, p.$("ndiFps").value, p.$("ndiOutFps").value], ["10.0.0.5", false, "20", "10"]);
  });

  it("follows the saved settings again once they are saved", async () => {
    const p = page();
    change(p.$("ndiServers"), "10.0.0.5");
    await p.$("ndiSave").onclick();
    await settle();
    assert.deepEqual([...p.sent[0].body.servers], ["10.0.0.5"]);
    assert.equal(p.$("ndiServers").value, "");
  });

  it("keeps a typed camera number through a redraw of the sources", () => {
    const p = page();
    change(p.$("ndiTable").querySelector(".ndicam"), "3");
    p.deliver(update);
    assert.equal(p.$("ndiTable").querySelector(".ndicam").value, "3");
  });

  it("keeps ticks and names on the Watch, panel video and Bridge cards", () => {
    const p = page();
    change(p.$("ndiWatchOn"), true, "change");
    change(p.$("ndiPanelVideoPick").querySelector("input[type=checkbox]"), true, "change");
    const name = () => p.$("ndiBridgeList").querySelector("input");
    name().value = "West";
    name().oninput();
    p.deliver({ ...update, bridge: [{ id: "b", name: "East", role: "join", address: "10.0.0.9", port: 5991 }] });
    assert.equal(p.$("ndiWatchOn").checked, true);
    assert.equal(p.$("ndiPanelVideoPick").querySelector("input[type=checkbox]").checked, true);
    assert.equal(name().value, "West");
  });
});
