// The Cameras page and its player: a held PTZ button keeps sending, and a player that fails lets its stream go.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const script = (name) => readFileSync(new URL(`../../app/modules/cameras/static/${name}`, import.meta.url), "utf8");
const settle = async () => { for (let i = 0; i < 20; i++) await new Promise((done) => setImmediate(done)); };

test("a player that fails after the camera answered aborts its request", async () => {
  class Source {
    static isTypeSupported() { return true; }
    addEventListener(name, done) { done(); }
    addSourceBuffer() { throw new Error("refused"); }
  }
  let sent;
  const window = { MediaSource: Source };
  const context = vm.createContext({
    window,
    AbortController,
    URL: { createObjectURL: () => "blob:1", revokeObjectURL: () => {} },
    fetch: async (url, o) => {
      sent = o.signal;
      return { ok: true, headers: { get: () => "avc1.64001f" }, body: {} };
    },
  });
  vm.runInContext(script("player.js"), context);
  const outer = new AbortController();
  await assert.rejects(window.relayCameraPlay({}, "/cameras/stream/c1", outer.signal, () => {}), /refused/);
  assert.equal(sent.aborted, true);
});

// A page with just enough DOM for the PTZ buttons: elements made on demand, and timers run by hand.
function page(answer) {
  const made = {}, timers = [], sent = [], asked = [];
  const element = (label) => ({
    label, hidden: false, textContent: "", value: "", children: [], on: {},
    addEventListener(name, f) { this.on[name] = f; },
    replaceChildren(...c) { this.children = c; },
    append(...c) { this.children.push(...c); },
    scrollIntoView() {}, removeAttribute() {}, load() {}, focus() {},
  });
  const $ = (id) => (made[id] ||= element(id));
  const camera = { id: "c1", name: "Door", url: "", ptz: "visca", presets: [], state: "idle", detail: "", shared: false };
  const window = { RelayAdmin: { $ } };
  const relayUI = {
    can: (p) => p !== "cameras.manage",
    note: () => () => {},
    buttons: () => (label, f) => Object.assign(element(label), { onclick: f }),
    el: (tag, attrs, ...children) => Object.assign(element(typeof children[0] === "string" ? children[0] : tag), { children: children.flat() }),
    pill: () => element("pill"),
    confirm: async (text) => { asked.push(text); return false; },
    api: async (method, url, body) => {
      if (method === "GET") return { cameras: [camera], share_port: 8000 };
      sent.push(body.action);
      return answer(body, sent.length);
    },
  };
  const context = vm.createContext({
    window, relayUI, AbortController,
    document: { getElementById: () => ({ hidden: false }), hidden: false },
    setInterval: (f, ms) => { timers.push({ f, ms }); return timers.length; },
    clearInterval: (n) => { if (timers[n - 1]) timers[n - 1].f = null; },
  });
  vm.runInContext(script("cameras.js"), context);
  // Open the camera's controls and hand back its first button, "Left".
  const open = async () => {
    await settle();
    const row = $("camList").children.at(-1);
    row.children[0].children.flat().find((c) => c.label === "Control").onclick();
    await settle();
    return $("camMoves").children[0];
  };
  const tick = async () => {
    for (const t of timers) if (t.ms === 2000 && t.f && t !== timers[0]) t.f();
    await settle();
  };
  return { open, tick, sent, asked };
}

test("a held button sends the move again until it is let go", async () => {
  const { open, tick, sent } = page(async () => ({ ok: true }));
  const left = await open();
  left.on.pointerdown();
  await settle();
  await tick();
  await tick();
  assert.deepEqual(sent, ["move", "move", "move"]);
  left.on.pointerup();
  await tick();
  assert.deepEqual(sent, ["move", "move", "move", "stop"]);
});

test("a move that is refused part way is not sent again, nor asked about", async () => {
  const { open, tick, sent, asked } = page(async (body, n) => {
    if (n > 1) throw new Error("That camera is on Program, so it was not moved.");
    return { ok: true };
  });
  const left = await open();
  left.on.pointerdown();
  await settle();
  await tick();
  await tick();
  assert.deepEqual(sent, ["move", "move"]);
  assert.deepEqual(asked, []);
});
