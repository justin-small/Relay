/*
 * The Audio Mixers page's Channel tab: the real script against a small stand-in for the browser.
 *
 * Run: node --test tests/js/
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { it } from "node:test";
import vm from "node:vm";

const settle = async () => { for (let i = 0; i < 20; i++) await new Promise(setImmediate); };

const CHANNEL = {
  channel: 1, source: "I/O Port 1 socket 34", preamp: { gain: 40.21, pad: false, phantom: true }, trim: { db: 8.92, polarity: false },
  model: { model: "Tube stage", in: true, tube: "Warm Pentode", level: -0.94, drive: 83 },
  hpf: { hz: 77.4, slope: "18 dB Butterworth", in: true }, lpf: null,
  gate: { type: "Dual Threshold Expander", in: true, depth: 21, attack: 0.05, hold: 50, release: 70.1, upper: -32.66, lower: -39.07, key: "Self keyed",
    filter: { low: 50, high: 20000, in: false } },
  insert_a: { used: false }, insert_b: { used: true },
  peq: { in: true, bands: [{ db: -6, hz: 1000, width: "1", type: "Bell", in: true }, { db: 6, hz: 10000, width: "1", type: "HF shelf", in: false }] },
  comp: { type: "Opto", in: true, key: null, filter: null, read: false },
  delay: { ms: 10, in: false }, direct_out: { db: 0 },
  level: { fader: -90, muted: true, held: false, pan: -3, main: true, mono: null, meter: -41.5 },
  sends: [{ name: "Band", on: true, pre: false, db: -8, pan: 0 }], fx: [], groups: ["Keys"], dcas: null, mute_groups: [2],
};

/** The tab's script after relay-ui.js, with `answer(path)` standing in for the server. */
function tab(answer) {
  const byId = {}, asked = [];
  const make = (tag) => ({
    tag, attrs: {}, dataset: {}, childNodes: [], listeners: {}, own: "", hidden: false, value: "",
    classList: { add() {}, toggle() {} }, closest: () => null,
    set textContent(t) { this.own = t; this.childNodes = []; }, get textContent() { return this.own + this.childNodes.map((n) => n.textContent).join(" "); },
    setAttribute(k, v) { this.attrs[k] = String(v); }, appendChild(n) { this.childNodes.push(n); return n; },
    addEventListener(k, f) { this.listeners[k] = f; }, nodeType: 1,
  });
  const $ = (id) => (byId[id] ||= make("div"));
  const win = {
    document: { createElement: make, createElementNS: (_, t) => make(t), createTextNode: (t) => ({ textContent: t, nodeType: 3 }), getElementById: $,
      visibilityState: "visible", activeElement: null },
    fetch: async (path) => { asked.push(path); const [status, body] = await answer(path); return { ok: status < 400, status, json: async () => body }; },
    setTimeout: () => 0, clearTimeout() {},
  };
  win.window = win;
  vm.createContext(win);
  for (const file of ["../../app/static/relay-ui.js", "../../app/modules/audio_mixers/static/audio_mixers_channel.js"])
    vm.runInContext(readFileSync(new URL(file, import.meta.url), "utf8"), win);
  const desk = (more) => ({ id: "a", name: "FOH", model: "avantis", connected: true, ahnet: "ready", strips: [{ key: "in1", name: "Keys" }, { key: "in2", absent: true }], ...more });
  const all = (n) => [n, ...n.childNodes.flatMap((c) => (c.childNodes ? all(c) : []))];
  return {
    asked, view: $("amChannelView"), error: $("amChannelErr"), section: $("amChannel"),
    async state(...desks) { $("amChannel").listeners["am:state"]({ detail: desks }); await settle(); }, desk,
    press(name) { all($("amChannelView")).find((n) => n.tag === "button" && n.textContent === name).onclick(); },
    text: () => $("amChannelView").textContent, all: () => all($("amChannelView")),
  };
}

it("shows each of the console's screens and what is not known", async () => {
  const t = tab(() => [200, CHANNEL]);
  await t.state(t.desk());
  assert.deepEqual(t.asked, ["/api/admin/audio_mixers/a/channel/1"]);
  const says = (screen, ...words) => { t.press(screen); for (const w of words) assert.ok(t.text().includes(w), `${screen}: ${w} in ${t.text()}`); };
  says("Preamp", "Muted", "-∞ dB", "I/O Port 1 socket 34", "+40.2 dB", "Warm Pentode", "83%");
  says("Filter", "77.4 Hz", "18 dB Butterworth", "The desk did not say.");
  says("Gate", "-32.7 dB", "-39.1 dB", "50 µs", "70.1 ms", "Self keyed", "Out (50.0 Hz to 20.00 kHz)");
  says("Ins A", "Nothing inserted");
  says("Comp", "Opto", "Manual Peak and Manual RMS", "Not known");
  says("Ins B", "In use", "cannot read what is inserted");
  says("Delay", "10.00 ms", "Out");
  says("Sends", "Band", "-8.0 dB", "Post fader", "Centre", "FX sends None");
  says("Routing", "Left 3", "Groups Keys", "DCAs Not known", "Mute groups 2", "Mono Not known");
});

it("draws the EQ from the bands that are in", async () => {
  const t = tab(() => [200, CHANNEL]);
  await t.state(t.desk());
  t.press("PEQ");
  const points = t.all().find((n) => n.tag === "polyline").attrs.points.split(" ").map((p) => p.split(",").map(Number));
  const lowest = points.reduce((a, b) => (b[1] > a[1] ? b : a));
  assert.ok(Math.abs(lowest[0] - 640 * Math.log10(50) / 3) < 5, `the dip is at 1 kHz: ${lowest}`);
  assert.ok(Math.abs(lowest[1] - (110 + 6 * 110 / 18)) < 1, `and 6 dB deep: ${lowest}`);
  assert.ok(Math.abs(points.at(-1)[1] - 110) < 3, "a band that is out does nothing");
});

it("asks nothing of a desk that cannot answer, and says why", async () => {
  const t = tab(() => [200, CHANNEL]);
  await t.state(t.desk({ ahnet: "off" }));
  assert.match(t.error.textContent, /AH-Net/);
  await t.state(t.desk({ connected: false }));
  assert.match(t.error.textContent, /not connected/);
  assert.deepEqual(t.asked, []);
  await t.state({ ...t.desk(), model: "x32" });
  assert.equal(t.section.hidden, true, "only an Avantis has this tab");

  const broken = tab(() => [503, { error: "The desk did not answer over AH-Net." }]);
  await broken.state(broken.desk());
  assert.equal(broken.error.textContent, "The desk did not answer over AH-Net.");
});
