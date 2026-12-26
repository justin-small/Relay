/*
 * The Command Center page's own script (#494) with the real shared helpers, against a small stand-in for the browser and the
 * server: it sends what was typed, asks Yes or No, saves tools and pipelines, and draws everything as text.
 *
 * Run: node --test tests/js/
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import vm from "node:vm";

class Node_ {
  constructor(tag) {
    this.tagName = tag.toUpperCase(); this.childNodes = []; this.className = ""; this.hidden = false; this.disabled = false; this.value = ""; this.dataset = {}; this.listeners = {}; this._text = "";
    // The element properties the page sets through relayUI.el, which assigns only what the element has.
    for (const k of ["type", "id", "htmlFor", "placeholder", "rows", "maxLength", "href", "title", "name", "autocomplete"]) this[k] = "";
    this.checked = false; this.selected = false; this.required = false; this.multiple = false;
  }
  setAttribute() {}
  get nodeType() { return 1; }
  appendChild(n) { this.childNodes.push(n); return n; }
  append(...all) { all.forEach((n) => this.appendChild(n)); }
  replaceChildren(...all) { this._text = ""; this.childNodes = all; }
  addEventListener(type, fn) { (this.listeners[type] ||= []).push(fn); }
  async fire(type, event = { preventDefault() {} }) { for (const fn of this.listeners[type] || []) await fn(event); }
  click() { return this.onclick ? this.onclick() : this.fire("click"); }
  focus() {}
  closest() { return null; }
  querySelectorAll() { return []; }
  get textContent() { return this._text + this.childNodes.map((c) => c.textContent).join(""); }
  set textContent(v) { this._text = String(v); this.childNodes = []; }
  get classList() { return { toggle() {} }; }
  /** Every element under this one with this tag. */
  all(tag) { return this.childNodes.flatMap((c) => (c.nodeType === 1 ? [...(c.tagName === tag ? [c] : []), ...c.all(tag)] : [])); }
}

const TOOL = { id: "obs.machine_scene", name: "obs-machine_scene", group: "obs", label: "Switch one OBS to a scene", description: "Put a scene on program.",
  risk: "confirm", permission: "obs.control", reads_only: false, available: true, on: true, mine: true,
  args: [{ name: "scene", about: "The scene's name", required: true, list: false, choices: [] }] };

const state = (more) => ({ ai: { model: "anthropic/claude-sonnet-5.5", ready: true, warning: null }, rehearsal: false, manage: true,
  tools: [TOOL], pipelines: [], conversations: [], approvals: [], ...more });

const settle = async () => { for (let i = 0; i < 50; i++) await Promise.resolve(); };

/** The page, loaded: `answers` maps "METHOD path" to what the server says. */
async function load(answers, relayCan) {
  const ids = new Map();
  const byId = (id) => { if (!ids.has(id)) ids.set(id, new Node_("div")); return ids.get(id); };
  const sent = [];
  const win = {
    document: { createElement: (t) => new Node_(t), createTextNode: (t) => ({ nodeType: 3, textContent: t }), getElementById: byId, hidden: false },
    location: { origin: "https://relay.test:8443" },
    setTimeout, clearTimeout,
    setInterval: () => 0,
    confirm: () => true,
    fetch: async (path, init) => {
      const key = `${init.method} ${path}`;
      const body = init.body ? JSON.parse(init.body) : null;
      sent.push({ key, body });
      const out = answers[key] || answers["GET /api/admin/mcp"];
      return { ok: true, status: 200, json: async () => out };
    },
    RelayAdmin: { $: byId },
    relayCan,
  };
  win.window = win;
  vm.createContext(win);
  for (const script of ["../../app/static/relay-ui.js", "../../app/modules/mcp/static/mcp.js"]) {
    vm.runInContext(readFileSync(new URL(script, import.meta.url), "utf8"), win);
  }
  await settle();
  return { $: byId, sent };
}

const button = (node, text) => node.all("BUTTON").find((b) => b.textContent === text);

describe("Command Center page", () => {
  it("says where an AI app connects and lists the tools with their switches", async () => {
    const { $ } = await load({ "GET /api/admin/mcp": state() });
    assert.equal($("ccEndpoint").textContent, "https://relay.test:8443/api/mcp");
    assert.match($("ccTools").textContent, /OBS \(1\).*obs-machine_scene.*Asks first/);
    assert.match($("ccModel").textContent, /claude-sonnet/);
  });

  it("without a key offers no chat, and links to the key's page only for someone who may save one (#1210)", async () => {
    const ai = { model: "anthropic/claude-sonnet-5.5", ready: false, warning: null };
    for (const allowed of [true, false]) {
      const { $ } = await load({ "GET /api/admin/mcp": state({ ai, rehearsal: true }) }, (key) => allowed || key !== "credentials.manage");
      assert.equal($("ccCompose").hidden, true);
      assert.equal($("ccNew").hidden, true);
      assert.equal($("ccTalk").hidden, true);
      assert.equal($("ccRehearsal").hidden, false);
      assert.deepEqual($("ccModel").all("A").map((a) => a.href), allowed ? ["#credentials"] : []);
      assert.equal(/Ask an Owner/.test($("ccModel").textContent), !allowed);
    }
    const old = await load({ "GET /api/admin/mcp": state({ ai, conversations: [{ id: 4, title: "Cut" }] }) });
    assert.equal(old.$("ccTalk").hidden, false, "earlier conversations can still be read");
    const ready = await load({ "GET /api/admin/mcp": state() });
    assert.equal(ready.$("ccCompose").hidden, false);
    assert.equal(ready.$("ccRehearsal").hidden, true);
  });

  it("sends what was typed, asks before the call, and posts the yes", async () => {
    const asked = { id: 4, title: "Cut", log: [{ kind: "you", text: "Cut to Worship" }], pending: [{ call: "a", words: "Switch one OBS to a scene (scene: Worship)" }] };
    const done = { id: 4, title: "Cut", pending: [], log: [{ kind: "call", text: "Switch", ok: true, result: "Done.", state: { program: "Worship" } }, { kind: "said", text: "<img src=x onerror=alert(1)>" }] };
    const { $, sent } = await load({ "GET /api/admin/mcp": state(), "POST /api/admin/mcp/chat": asked, "POST /api/admin/mcp/chat/confirm": done });
    $("ccSay").value = "Cut to Worship";
    await $("ccSend").click();
    await settle();
    assert.deepEqual(sent.find((s) => s.key === "POST /api/admin/mcp/chat").body, { conversation: null, message: "Cut to Worship" });
    assert.match($("ccPending").textContent, /scene: Worship/);
    assert.equal($("ccSend").disabled, true, "no more until the question is answered");
    await button($("ccPending"), "Yes").click();
    await settle();
    assert.deepEqual(sent.find((s) => s.key === "POST /api/admin/mcp/chat/confirm").body, { conversation: 4, answers: { a: true } });
    assert.match($("ccLog").textContent, /Done\..*Worship/s);
    assert.ok($("ccLog").textContent.includes("<img src=x onerror=alert(1)>"), "a model's markup is shown as words");
    assert.equal($("ccLog").all("IMG").length, 0);
  });

  it("shows a waiting call from an AI app and answers it", async () => {
    const approvals = [{ id: 9, name: "Sam", client: "Claude Desktop", words: "Next slide" }];
    const { $, sent } = await load({ "GET /api/admin/mcp": state({ approvals }), "POST /api/admin/mcp/approvals/9": { approvals: [] } });
    assert.match($("ccApprovals").textContent, /Next slide \(Claude Desktop, as Sam\)/);
    await button($("ccApprovals"), "No").click();
    await settle();
    assert.deepEqual(sent.find((s) => s.key === "POST /api/admin/mcp/approvals/9").body, { allow: false });
    assert.equal($("ccWaiting").hidden, true);
  });

  it("saves a tool switched off and a pipeline made of steps", async () => {
    const { $, sent } = await load({ "GET /api/admin/mcp": state() });
    const box = $("ccTools").all("INPUT")[0];
    box.checked = false;
    await box.fire("change");
    assert.deepEqual(sent.find((s) => s.key === "PUT /api/admin/mcp/tools").body, { disabled: ["obs.machine_scene"] });
    $("ccName").value = "Service start";
    await $("ccAddStep").click();
    const pick = $("ccSteps").all("SELECT")[0];
    pick.value = "obs.machine_scene";
    await pick.fire("change");
    const scene = $("ccSteps").all("INPUT")[0];
    scene.value = "Worship";
    await scene.fire("input");
    await $("ccSavePipeline").click();
    await settle();
    assert.deepEqual(sent.find((s) => s.key === "PUT /api/admin/mcp/pipelines").body,
      { pipelines: [{ name: "Service start", description: "", steps: [{ command: "obs.machine_scene", args: { scene: "Worship" } }] }] });
  });
});
