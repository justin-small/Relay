/*
 * Saving a page must not erase or replace what is stored (#1045): the real page scripts against a small stand-in for the
 * browser, checking the body each Save sends.
 *
 * Run: node --test tests/js/
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { describe, it } from "node:test";
import vm from "node:vm";

class Node_ {
  constructor(tag) { this.tagName = tag.toUpperCase(); this.childNodes = []; this.attrs = {}; this.className = ""; this.hidden = false; this._text = ""; this._value = ""; }
  get nodeType() { return 1; }
  get children() { return this.childNodes.filter((c) => c.nodeType === 1); }
  appendChild(n) { this.childNodes.push(n); n.parent = this; return n; }
  append(...nodes) { nodes.forEach((n) => this.appendChild(typeof n === "string" ? new Text_(n) : n)); }
  replaceChildren(...nodes) { this.childNodes = []; this.append(...nodes); }
  remove() { this.parent.childNodes = this.parent.childNodes.filter((c) => c !== this); }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  addEventListener() {}
  closest(q) { return q === ".page" ? this : null; }
  getContext() { return new Proxy({}, { get: () => () => {}, set: () => true }); }
  contains() { return false; }
  scrollIntoView() {}
  get textContent() { return this._text + this.childNodes.map((c) => c.textContent).join(""); }
  set textContent(v) { this._text = String(v); this.childNodes = []; }
  get classList() { return { toggle() {} }; }
  all() { return this.children.flatMap((c) => [c, ...c.all()]); }
  // A select takes only a value one of its options has, as a browser does.
  get value() { return this._value; }
  set value(v) { this._value = this.tagName !== "SELECT" || this.all().some((o) => o.tagName === "OPTION" && o.value === String(v)) ? String(v) : ""; }
  get options() { return this.all().filter((o) => o.tagName === "OPTION"); }
  get selectedIndex() { return this.options.findIndex((o) => o.value === this.value); }
  querySelectorAll(q) {
    const attr = /^\[([\w-]+)(?:="([^"]*)")?\]$/.exec(q);
    return this.all().filter((n) => (attr ? attr[1] in n.attrs && (attr[2] === undefined || n.attrs[attr[1]] === attr[2]) : n.tagName === q.toUpperCase()));
  }
  querySelector(q) { return this.querySelectorAll(q)[0] || null; }
}
class Text_ { constructor(t) { this.textContent = t; } get nodeType() { return 3; } }

const settle = async () => { for (let i = 0; i < 20; i++) await new Promise(setImmediate); };

/** The page's script after relay-ui.js, with `answer(method, path)` standing in for the server. */
function page(script, answer, extra = {}) {
  const byId = {};
  const $ = (id) => (byId[id] ||= new Node_(id === "screenState" || id === "scBuilding" ? "select" : "div"));
  const sent = [];
  const win = {
    document: { createElement: (t) => new Node_(t), createTextNode: (t) => new Text_(t), getElementById: $, hidden: false, visibilityState: "visible" },
    fetch: async (path, init) => {
      sent.push({ method: init.method, path, body: init.body && JSON.parse(init.body) });
      const [status, body] = await answer(init.method, path);
      return { ok: status < 400, status, json: async () => body };
    },
    RelayAdmin: { $, okMsg() {}, agoText: () => "" },
    setTimeout: () => 0, clearTimeout() {}, setInterval: () => 0,
    ...extra,
  };
  win.window = win;
  vm.createContext(win);
  for (const file of ["../../app/static/relay-ui.js", script]) vm.runInContext(readFileSync(new URL(file, import.meta.url), "utf8"), win);
  const find = (root, text) => $(root).all().find((n) => n.tagName === "BUTTON" && n.textContent === text);
  return { $, sent, find, win, puts: () => sent.filter((r) => r.method !== "GET") };
}

describe("the UPS page", () => {
  const state = { units: [], events: [], interval_s: 30, low_pct: 20, button: "", has_community: false, network: "" };

  it("sends nothing before the saved rows have loaded", async () => {
    const p = page("../../app/modules/ups/static/ups.js", () => new Promise(() => {}));
    await p.$("upsSave").onclick();
    assert.deepEqual(p.puts(), []);
  });

  it("saves the saved rows and the one just added", async () => {
    const p = page("../../app/modules/ups/static/ups.js", async () => [200, { ...state, units: [{ name: "Rack", host: "10.0.0.2", port: 161, status: "mains" }] }]);
    await settle();
    p.$("upsAdd").onclick();
    const row = p.$("upsUnits").querySelectorAll("[data-unit]")[1];
    row.querySelector('[data-k="name"]').value = "Booth";
    row.querySelector('[data-k="host"]').value = "10.0.0.3";
    await p.$("upsSave").onclick();
    assert.deepEqual(p.puts()[0].body.units, [{ name: "Rack", host: "10.0.0.2", port: 161 }, { name: "Booth", host: "10.0.0.3", port: 161 }]);
  });
});

describe("the Screens page", () => {
  it("leaves content that is not listed just now alone", async () => {
    const screen = { id: 1, name: "Lobby", kind: "browser", place_id: null, address: "", online: true, links: [], now: {},
      hold: { kind: "", ref: "" }, normal: { kind: "board", ref: "gone" }, during: { kind: "signage", ref: "7" }, schedule: "schedule:gone" };
    const frame = { screens: [screen], places: [], boards: [], playlists: [], schedules: [], signage_on: false, limits: { name: 60 } };
    const p = page("../../app/static/screens.js", async (method, path) => [200, path.endsWith("buildings") ? { several: false, organization: { name: "" }, buildings: [], limits: {} } : frame]);
    await settle();
    await p.find("scMain", "Edit").onclick();
    await p.find("scEdit", "Save").onclick();
    assert.deepEqual(p.puts().map((r) => r.body), [{ place_id: null, name: "Lobby" }]);
  });
});

describe("the YouTube schedule", () => {
  const schedule = { on: true, privacy: "public", days_ahead: 7, title: "", description: "", stream_id: "", plan_types: ["671659"], rules: [] };
  const data = { schedule, upcoming: [], links: [], pc: true, can_write: true, zone: "" };

  async function saved(publishing) {
    const p = page("../../app/modules/youtube/static/ytschedule.js", async (method, path) => (path.endsWith("/publishing") ? publishing : [200, data]), { relayCan: () => true });
    await settle();
    await p.find("ytSchedule", "Save schedule").onclick();
    return p.puts()[0].body;
  }

  it("keeps the followed types when the list could not be read", async () => {
    assert.equal("plan_types" in (await saved([502, { error: "no" }])), false);
  });

  it("keeps a followed type that has no box", async () => {
    assert.deepEqual([...(await saved([200, { channels: [], service_types: [{ id: "9", name: "Other" }] }])).plan_types], ["671659"]);
  });
});

describe("the YouTube page", () => {
  const link = { id: "l1", episode: "Sunday", match: "date", auto: true, video: "", target: null };
  const state = (checked_at) => ({ schedule: { on: true, privacy: "public", days_ahead: 7, title: "", description: "", stream_id: "", plan_types: [], rules: [] },
    upcoming: [], links: [link], pc: false, can_write: true, zone: "", checked_at });

  for (const button of ["Check now", "Send now"]) {
    it(`keeps an unsaved schedule when ${button} is pressed`, async () => {
      let checked = 0;
      const p = page("../../app/modules/youtube/static/ytschedule.js", async () => [200, state(++checked)], { relayCan: () => true });
      await settle();
      const title = () => p.$("ytSchedule").all().find((n) => n.tagName === "INPUT" && n.maxLength === 100);
      title().value = "Half typed";
      p.$("ytSchedule").all().find((n) => n.tagName === "DETAILS").oninput();
      await p.find(button === "Send now" ? "ytLinks" : "ytSchedule", button).onclick();
      assert.equal(title().value, "Half typed");
      await p.find("ytSchedule", "Save schedule").onclick();
      assert.equal(p.puts().at(-1).body.title, "Half typed");
      assert.equal(title().value, "");
    });
  }

  it("says what the sign-in lets Relay do", async () => {
    let intro = "";
    page("../../app/modules/youtube/static/youtube.js", async () => [200, {}], { relayCan: () => true, RelayOAuth: { mount: (_el, _path, opts) => { intro = opts.intro; } } });
    await settle();
    assert.match(intro, /Relay reads whether it is live, and schedules streams if you turn that on\./);
    assert.doesNotMatch(intro, /only reads/);
  });

  describe("the expected stream (#1224)", () => {
    const watch = (id) => "https://www.youtube.com/watch?v=" + id;
    const live = { account: { state: "connected" }, settings: { live_s: 60, idle_s: 600 }, broadcasts: [], live: true, checked_at: 1,
      expected: { id: "AAAAAAAAAA1", title: "Sunday Worship", start: 1, watch: watch("AAAAAAAAAA1"), state: "ready", checked_at: 1, verdict: "waiting",
        words: "YouTube says this stream has not started.", others: [{ title: "Last week", watch: watch("BBBBBBBBBB2") }],
        encoder: { name: "Stream PC", sending: true, event: "different", words: "The encoder is set to a different stream." } },
      choose: { id: "AAAAAAAAAA1", title: "Sunday Worship", start: 1, encoder: "enc_1", streams: [{ id: "CCCCCCCCCC3", title: "Evening", start: 2 }], encoders: [] } };
    const open = async (data, manage = true) => {
      const ticks = [];
      const p = page("../../app/modules/youtube/static/youtube.js", async () => [200, data], { relayCan: () => manage, RelayOAuth: { mount() {} }, setInterval: (f) => ticks.push(f) });
      await settle();
      return { ...p, ticks };
    };

    it("links the expected stream first and names the other live one", async () => {
      const p = await open(live, false);
      const links = p.$("ytExpectedNow").all().filter((n) => n.tagName === "A").map((n) => [n.textContent.trim(), n.href || n.attrs.href]);
      assert.match(links[0][0], /^Open the expected stream/);
      assert.deepEqual(links.map((l) => l[1]), [watch("AAAAAAAAAA1"), watch("BBBBBBBBBB2")]);
      const text = p.$("ytExpectedNow").textContent;
      assert.match(text, /Not live/);
      assert.match(text, /Stream PC, sending/);
      assert.match(text, /set to a different stream/);
      assert.match(text, /Also live, and not the expected stream: Last week/);
      assert.equal(p.$("ytExpectedNow").all().some((n) => n.tagName === "BUTTON"), false, "nothing here can stop or start a stream");
    });

    it("keeps a saved stream and encoder that are not listed, and a choice across a refresh", async () => {
      const p = await open(live);
      const picks = () => p.$("ytExpectedForm").all().filter((n) => n.tagName === "SELECT");
      assert.deepEqual(picks().map((s) => s.value), ["AAAAAAAAAA1", "enc_1"]);
      picks()[0].value = "CCCCCCCCCC3";
      p.ticks.forEach((f) => f());
      await settle();
      await p.find("ytExpectedForm", "Save").onclick();
      assert.deepEqual(p.puts().at(-1), { method: "PUT", path: "/api/admin/youtube/expected", body: { id: "CCCCCCCCCC3", encoder: "enc_1" } });
    });

    it("shows no choice to someone who may not make it", async () => {
      const { choose, ...seen } = live;
      const p = await open(seen, false);
      assert.equal(p.$("ytExpectedForm").hidden, true);
    });
  });
});

describe("Racks and closets", () => {
  const M = createRequire(import.meta.url)("../../app/static/network_map.js");

  it("names what was taken out, and nothing it does not list", () => {
    const before = [{ name: "Booth", gear: ["sw1", "sw2"] }, { name: "Attic", gear: ["sw3"] }];
    const after = [{ name: "Booth", gear: ["sw1"] }, { name: "Attic", gear: [] }];
    assert.deepEqual(M.placesBody(before, after), { places: [{ name: "Booth", gear: ["sw1"] }], unplaced: ["sw2", "sw3"], removed: ["Attic"] });
  });
});

describe("the DMX page", () => {
  const state = { universes: [], snapshots: [{ id: "s1", name: "Warm", universes: 1 }], nodes: [], buttons: [], house: "", priority: 100,
    send_to: "", poll_targets: [], alert_button: "", sending: null, error: "", polling: false };

  it("keeps typed settings when another control saves", async () => {
    const p = page("../../app/modules/dmx/static/dmx.js", async () => [200, state], { relayCan: () => true });
    await settle();
    p.$("dmxTo").value = "10.0.0.255";
    p.$("dmxTo").oninput();
    await p.find("dmxSnapshots", "Use as house lights").onclick();
    assert.deepEqual(p.puts()[0].body, { house: "s1" });
    assert.equal(p.$("dmxTo").value, "10.0.0.255");
  });
});

describe("the Tally Arbiter page", () => {
  it("keeps what was typed when a save is refused", async () => {
    const state = { host: "10.0.0.2", port: 4455, configured: true, connected: true, error: "", cameras: [] };
    const ticks = [];
    let polled = 0;
    const p = page("../../app/modules/tally_arbiter/static/tally_arbiter.js",
      async (method) => (method === "PUT" ? [400, { error: "no" }] : [200, { ...state, error: String(++polled) }]),
      { relayCan: () => true, setInterval: (f) => ticks.push(f) });
    await settle();
    p.$("taHost").value = "ta.local";
    p.$("taHost").oninput();
    await p.$("taSave").onclick();
    ticks.forEach((f) => f());
    await settle();
    assert.equal(p.$("taHost").value, "ta.local");
  });
});

describe("the RF monitor page", () => {
  const view = () => ({ settings: { band: { start_mhz: 470, stop_mhz: 608 }, margin_db: 10, dropout_s: 2, unknown_db: 20, scan_min: 0, alerts_on: true,
    ignore_mhz: [], button: "", notify: [], baseline: "" }, buttons: [], button_id: "", events: [], strangers: [], preflight: null, gains: [], network: "",
    button_problem: "", devices: [{ id: "d1", name: "SDR", source: "local", state: "reading" }], mics: [] });

  async function rf() {
    const ticks = [];
    const p = page("../../app/modules/rf_monitor/static/rf_monitor.js", async (method, path) => {
      if (path.endsWith("/preflight")) return [409, { error: "A sweep is running." }];
      if (path.endsWith("/baselines")) return [200, { baselines: [{ id: "b1", name: "Empty room", at: 0 }] }];
      if (path.endsWith("/clips")) return [200, { clips: [] }];
      if (path.endsWith("/people")) return [200, { people: [] }];
      if (path.endsWith("/crosscheck")) return [200, { available: false }];
      return [200, view()];
    }, { relayCan: () => true, setInterval: (f) => ticks.push(f), addEventListener() {}, getComputedStyle: () => ({ getPropertyValue: () => "" }),
      requestAnimationFrame: () => 0 });
    await settle();
    const poll = async () => { ticks.forEach((f) => f()); await settle(); };
    return { ...p, poll };
  }

  it("keeps the field being typed in, and what an action said, across a poll", async () => {
    const p = await rf();
    const name = () => p.$("rfDevices").all().find((n) => n.tagName === "INPUT");
    const before = name();
    await p.$("rfPre").onclick();
    await p.poll();
    assert.equal(name(), before);
    assert.equal(p.$("rfErr").textContent, "A sweep is running.");
  });

  it("uses a baseline for the alerts", async () => {
    const p = await rf();
    await p.find("rfBases", "Use for alerts").onclick();
    assert.deepEqual(p.puts().map((r) => [r.path.split("/").pop(), r.body]), [["baseline", { id: "b1" }]]);
  });
});
