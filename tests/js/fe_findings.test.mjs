/*
 * The front-end audit findings FE-04 to FE-15: the real page scripts against a small stand-in for the browser.
 * admin.js is one closure that needs the whole panel, so its fixes are checked in the browser instead.
 *
 * Run: node --test tests/js/
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import vm from "node:vm";

class Node_ {
  constructor(tag) {
    Object.assign(this, { tagName: tag.toUpperCase(), childNodes: [], attrs: {}, className: "", hidden: false, _text: "", _value: "",
      type: "", disabled: false, checked: false, selected: false, maxLength: 0, max: "", min: "", htmlFor: "", id: "", tabIndex: 0 });
    this.dataset = {};
  }
  get nodeType() { return 1; }
  get children() { return this.childNodes.filter((c) => c.nodeType === 1); }
  get firstChild() { return this.childNodes[0] || null; }
  appendChild(n) { this.childNodes.push(n); n.parent = this; return n; }
  insertBefore(n) { this.childNodes.unshift(n); n.parent = this; return n; }
  append(...nodes) { nodes.forEach((n) => this.appendChild(typeof n === "string" ? new Text_(n) : n)); }
  replaceChildren(...nodes) { this.childNodes = []; this.append(...nodes); }
  replaceWith(n) { const list = this.parent?.childNodes || [], i = list.indexOf(this); if (i >= 0) { list[i] = n; n.parent = this.parent; } }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  addEventListener(type, fn) { (this.on ||= {})[type] = fn; }
  contains() { return false; }
  get textContent() { return this._text + this.childNodes.map((c) => c.textContent).join(""); }
  set textContent(v) { this._text = String(v); this.childNodes = []; }
  get classList() { return { toggle() {} }; }
  all() { return this.children.flatMap((c) => [c, ...c.all()]); }
  get value() { return this._value; }
  set value(v) { this._value = String(v); }
  querySelectorAll() { return []; }
}
class Text_ { constructor(t) { this.textContent = t; } get nodeType() { return 3; } }

const settle = async () => { for (let i = 0; i < 20; i++) await new Promise(setImmediate); };

/** The page's script after relay-ui.js, with `answer(method, path, body)` standing in for the server. */
function page(script, answer) {
  const byId = {};
  const $ = (id) => (byId[id] ||= new Node_("div"));
  const sent = [], timers = [];
  const win = {
    document: { createElement: (t) => new Node_(t), createTextNode: (t) => new Text_(t), getElementById: $, hidden: false,
      visibilityState: "visible", activeElement: null, querySelectorAll: () => [] },
    fetch: async (path, init) => {
      const body = init.body && JSON.parse(init.body);
      sent.push({ method: init.method, path, body });
      const [status, out] = await answer(init.method, path, body);
      return { ok: status < 400, status, json: async () => out };
    },
    RelayAdmin: { $, okMsg() {} },
    setTimeout: (fn) => timers.push(fn), clearTimeout() {}, setInterval: () => 0,
  };
  win.window = win;
  vm.createContext(win);
  for (const file of ["../../app/static/relay-ui.js", script].filter(Boolean)) {
    vm.runInContext(readFileSync(new URL(file, import.meta.url), "utf8"), win);
  }
  const find = (id, text) => $(id).all().find((n) => n.tagName === "BUTTON" && n.textContent === text);
  const tags = (id, tag) => $(id).all().filter((n) => n.tagName === tag);
  return { $, sent, timers, find, tags, win, posts: () => sent.filter((r) => r.method !== "GET") };
}

describe("the AI models page while a model downloads (FE-05)", () => {
  const offline = { supported: true, speakers: false, speakers_size: 1e6, downloading: "m1", downloaded: 1e6, error: null,
    models: [{ id: "m1", label: "Small", installed: false, size: 9e6 }] };
  const state = () => ({ keys: { vercel: true, openai: true }, tasks: [{ id: "t", label: "Translate", note: "", kind: "language",
    provider: "vercel", model: "a/b", openai_model: "c", has_key: true }],
  transcription: { backend: "scribe", backends: [{ id: "scribe", label: "Scribe", price_per_hour: null, available: true }],
    scribe_model: "s", openai_model: "o", offline_model: "m1", offline_fallback: false, offline_after_s: 10, offline } });

  it("updates the progress and keeps the choices on screen", async () => {
    let downloaded = 1e6;
    const p = page("../../app/static/aimodels.js", (method, path) => {
      const s = state();
      s.transcription.offline = { ...offline, downloaded };
      return [200, path === "/api/admin/ai" ? s : { models: [] }];
    });
    await settle();
    const provider = p.tags("aiTasks", "SELECT")[0];
    provider.value = "openai";
    downloaded = 4e6;
    p.timers.at(-1)();
    await settle();
    assert.equal(p.tags("aiTasks", "SELECT")[0], provider);
    assert.equal(provider.value, "openai");
    assert.match(p.$("aiTranscription").textContent, /Downloading: 4 MB of 9 MB/);
  });

  it("moves a task to OpenRouter with a model from its own list", async () => {
    const model = (id) => ({ id, name: id, type: "language", price: "free", free: true });
    const p = page("../../app/static/aimodels.js", (method, path) => {
      if (method === "POST") return [200, {}];
      const s = state();
      s.keys.openrouter = true;
      s.tasks[0].openrouter_model = "x/one";
      return [200, path === "/api/admin/ai" ? s : { models: [model("a/b")], error: null, openrouter: { models: [model("x/one"), model("x/two")], error: null } }];
    });
    await settle();
    const [provider, , openrouter] = p.tags("aiTasks", "SELECT");
    provider.value = "openrouter";
    openrouter.value = "x/two";
    p.find("aiTasks", "Save").on.click();
    await settle();
    assert.deepEqual(JSON.parse(JSON.stringify(p.posts()[0].body.ai.tasks.t)), { provider: "openrouter", model: "a/b", openrouter_model: "x/two", openai_model: "c" });
    assert.match(p.$("aiCatalogue").textContent, /1 models from Vercel's list.*2 models from OpenRouter's list/);
  });
});

describe("the Audio bus page (FE-13)", () => {
  const view = { config: { lanes: [], outputs: [] }, status: {}, setup: {}, sources: [], outputs: [], input_devices: [], output_devices: [] };

  it("keeps unsaved rows through a rescan", async () => {
    const p = page(null, (method, path) => [200, path.startsWith("/api/admin/audiobus") ? structuredClone(view) : {}]);
    p.$("page-audiobus").hidden = false;
    p.win.relayUI.routeEditor = () => ({ reload() {} });
    p.win.CustomEvent = class { constructor(type) { this.type = type; } };
    p.$("page-audiobus").dispatchEvent = (ev) => p.$("page-audiobus").on[ev.type](ev);
    vm.runInContext(readFileSync(new URL("../../app/static/audiobus.js", import.meta.url), "utf8"), p.win);
    await settle();
    p.$("abAddLane").onclick();
    await p.$("abRescan").onclick();
    await p.$("abSave").onclick();
    assert.equal(p.posts()[0].body.lanes.length, 1);
  });
});

describe("route presets in the shared editor (FE-15)", () => {
  const channels = [{ ref: "ch:1", shown: "Out", gear_name: "Bus", kind: "audio", ends: [{ direction: "destination" }] }];

  it("saves what the destinations take and lists the scope's presets", async () => {
    const salvos = [{ id: 7, name: "Sunday", scope: "audio" }, { id: 8, name: "Cameras", scope: "ndi" }];
    const p = page(null, (method, path) => [200, path.includes("channels") ? { channels } : { routes: [], salvos }]);
    p.win.relayUI.routeEditor(p.$("host"), { kind: "audio", presets: "audio" });
    await settle();
    const text = p.$("host").textContent;
    assert.match(text, /Sunday/);
    assert.doesNotMatch(text, /Cameras/);
    const name = p.tags("host", "INPUT")[0];
    name.value = "Midweek";
    p.find("host", "Save current routes").on.click();
    await settle();
    assert.deepEqual(p.posts()[0], { method: "POST", path: "/api/admin/routes/salvos",
      body: { destinations: ["ch:1"], scope: "audio", name: "Midweek" } });
  });
});
