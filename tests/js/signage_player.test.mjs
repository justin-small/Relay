// The signage player: the date it reads in Relay's zone, a video that breaks part way, and a pushed file that will not load.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

process.env.TZ = "Pacific/Kiritimati"; // the device is 14 hours ahead of UTC

function load() {
  const timers = [], posted = [];
  const window = {};
  const context = vm.createContext({
    window,
    Date,
    fetch: async (url, o) => { posted.push([url, JSON.parse(o.body)]); },
    setTimeout: (f, ms) => { timers.push({ f, ms }); return timers.length; },
    clearTimeout: (n) => { if (timers[n - 1]) timers[n - 1].f = null; },
    setInterval: (f, ms) => { timers.push({ f, ms, every: true }); return timers.length; },
    clearInterval: (n) => { if (timers[n - 1]) timers[n - 1].f = null; },
  });
  vm.runInContext(readFileSync(new URL("../../app/modules/signage/static/player.js", import.meta.url), "utf8"), context);
  // A player with no page around it: only what each test drives.
  const player = (opts = {}) => Object.assign(Object.create(window.SignagePlayer.prototype), {
    opts, offset: 0, today: "", endedIds: [], failed: null, tk: null, timer: null, current: null, _endWatch: null,
    over: { style: {}, innerHTML: "", querySelector: () => null, appendChild: () => {} },
  });
  // Run the newest timeout waiting, and say how long it was for.
  const fire = () => {
    const t = timers.filter((x) => x.f && !x.every).at(-1);
    const f = t.f;
    t.f = null;
    f();
    return t.ms;
  };
  return { player, timers, posted, fire };
}

test("today is Relay's day, whatever zone the screen's clock is in", () => {
  const p = load().player();
  p.offset = Date.parse("2026-12-20T23:00:00Z") - Date.now(); // 6 pm on the 20th in New York
  p.today = "2026-12-20";
  p.utcOffset = -300;
  assert.equal(p._day(), "2026-12-20");
  p.offset = Date.parse("2026-12-21T05:30:00Z") - Date.now(); // past midnight there, with Relay down since
  assert.equal(p._day(), "2026-12-21");
});

test("a video that errors or stops moving after it started is left", () => {
  for (const fails of ["error", "stall"]) {
    const { player, timers, fire } = load();
    const p = player();
    let moved = 0;
    p.next = () => { moved += 1; };
    const el = { currentTime: 3, ended: false, error: null };
    p.current = { el };
    p._watchVideo(el);
    if (fails === "error") el.sgBroke();
    else for (let i = 0; i < 3; i++) timers.find((t) => t.every).f();
    fire();
    assert.equal(moved, 1, fails);
  }
});

test("a pushed file that will not load is reported and tried again, less often each time", () => {
  const { player, posted, fire } = load();
  const p = player({ nowUrl: "/now" });
  let tries = 0, resumed = 0;
  p._element = (item, done) => { tries += 1; done(null); };
  p._unwatch = () => {};
  p.next = () => { resumed += 1; };
  const t = { id: 7, kind: "push", label: "Notice", mode: "cleared", item: { type: "image" } };
  p._takeover(t);
  assert.equal(tries, 1);
  assert.equal(resumed, 1, "the playlist carries on");
  assert.match(posted.at(-1)[1].label, /Could not load the pushed file Notice/);
  p._takeover(t); // the next state still names it: the wait stands
  assert.equal(tries, 1);
  assert.equal(fire(), 5000);
  assert.equal(tries, 2);
  assert.equal(fire(), 10000);
  p._takeover(null); // cleared by the operator
  assert.equal(p.failed, null);
});
