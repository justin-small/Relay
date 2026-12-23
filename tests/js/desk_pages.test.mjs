/*
 * The desk and recorder pages (audit DESK-33 and DESK-37): the real page scripts against a small stand-in for the browser.
 *
 * Run: node --test tests/js/
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import vm from "node:vm";

const settle = async () => { for (let i = 0; i < 20; i++) await new Promise(setImmediate); };

/** The page's script after relay-ui.js, with `answer(method, path)` standing in for the server. */
function page(script, answer) {
  const byId = {};
  const make = () => ({
    value: "", textContent: "", hidden: false, childNodes: [],
    setAttribute() {}, appendChild(n) { this.childNodes.push(n); }, append(...n) { this.childNodes.push(...n); },
    replaceChildren(...n) { this.childNodes = n; }, querySelectorAll: () => [], contains: () => false, classList: { toggle() {} },
  });
  const $ = (id) => (byId[id] ||= make());
  const sent = [], ticks = [];
  const win = {
    document: { createElement: make, createTextNode: (t) => ({ textContent: t }), getElementById: $, hidden: false, activeElement: null },
    fetch: async (path, init) => {
      sent.push({ method: init.method, path, body: init.body && JSON.parse(init.body) });
      const [status, body] = await answer(init.method, path);
      return { ok: status < 400, status, json: async () => body };
    },
    RelayAdmin: { $ }, relayCan: () => true,
    setTimeout: () => 0, clearTimeout() {}, setInterval: (f) => ticks.push(f),
  };
  win.window = win;
  vm.createContext(win);
  for (const file of ["../../app/static/relay-ui.js", script]) vm.runInContext(readFileSync(new URL(file, import.meta.url), "utf8"), win);
  return { $, sent, tick: async () => { ticks.forEach((f) => f()); await settle(); } };
}

for (const [name, script, box, save] of [
  ["Open Sound Meter", "../../app/modules/open_sound_meter/static/open_sound_meter.js", "osmPort", "osmSave"],
  ["ProdMesh RTA", "../../app/modules/prodmesh_rta/static/prodmesh_rta.js", "pmUrl", "pmSave"],
]) {
  describe(`the ${name} page`, () => {
    it("keeps a refused value in its box", async () => {
      let packets = 0;
      const p = page(script, async (method) => (method === "PUT" ? [400, { error: "no" }]
        : [200, { port: 9999, url: "", packets: ++packets, messages: packets, unknown: 0, samples: [] }]));
      await settle();
      p.$(box).value = "70000";
      p.$(box).oninput();
      await p.$(save).onclick();
      await p.tick();
      assert.equal(p.$(box).value, "70000");
    });
  });
}

describe("the Ableton page", () => {
  it("counts a bar of 6/8 as three of Live's beats", async () => {
    const p = page("../../app/modules/ableton/static/ableton.js", async () => [200, {
      helper: true, bridge: true, running: true, sets_folder: false, song: { tempo: 90, sig: [6, 8], cues: [], time: 0 }, tracks: [], scenes: [] }]);
    await settle();
    p.$("ablCueName").value = "Bridge";
    p.$("ablCueBar").value = "5";
    await p.$("ablCueAdd").onclick();
    assert.equal(p.sent.find((r) => r.method === "POST").body.time, 12);
  });
});
