// The signage player: the date it reads in Relay's zone, a video that breaks part way, and a pushed file that will not load.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

process.env.TZ = "Pacific/Kiritimati"; // the device is 14 hours ahead of UTC

function load() {
  const timers = [], posted = [], sources = [];
  const window = { removeEventListener: () => {} };
  // As a browser's: CLOSED (2) after an answer that is not a 200, and then it never tries again by itself.
  class EventSource {
    constructor(url) { this.url = url; this.readyState = 0; this.closed = false; this.heard = {}; sources.push(this); }
    addEventListener(type, f) { this.heard[type] = f; }
    close() { this.readyState = 2; this.closed = true; }
    fail(readyState) { this.readyState = readyState; if (this.onerror) this.onerror(); }
  }
  const context = vm.createContext({
    window,
    EventSource,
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
    opts, skipped: [], frameWait: {}, offset: 0, today: "", endedIds: [], failed: null, tk: null, timer: null, current: null, _endWatch: null,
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
  return { player, timers, posted, sources, fire };
}

test("a screen answered with an error opens its stream again after a wait", () => {
  const { player, timers, sources, fire } = load();
  const loaded = [];
  const p = player();
  p.load = (state) => loaded.push(state);
  p.follow("/state", "/events");
  assert.equal(sources.length, 1);
  const waiting = () => timers.filter((t) => t.f && !t.every && t.ms < 45000).length; // the silence timer aside
  sources[0].fail(0); // a dropped connection: the browser retries this one itself
  assert.equal(waiting(), 0);
  sources[0].fail(2); // a 503 or 404: closed for good
  assert.equal(sources.length, 1, "not at once");
  assert.ok(fire() >= 1000);
  assert.deepEqual([sources.length, sources[1].url], [2, "/events"]);
  sources[1].onmessage({ data: '{"v":2}' });
  assert.equal(loaded.at(-1).v, 2, "and what it then says is shown");
  sources[1].fail(2);
  p.root = {}; p.layers = []; p._unwatch = () => {}; p._onResize = null;
  p.stop();
  assert.equal(timers.filter((t) => t.f && !t.every).length, 0, "a player that is gone opens no more");
});

test("a stream that goes quiet is opened again, and the screen is not reported online until it is heard", () => {
  const { player, timers, posted, sources } = load();
  const p = player({ nowUrl: "/now" });
  p.load = () => {};
  p.follow("/state", "/events");
  const quiet = () => timers.filter((t) => t.f && t.ms === 45000);
  const goQuiet = () => { const [t] = quiet(); const f = t.f; t.f = null; f(); };
  p._report({ id: 3, label: "Welcome" });
  assert.equal(posted.length, 1);

  const first = quiet()[0];
  sources[0].heard.ping(); // Relay's heartbeat
  assert.equal(first.f, null, "a ping starts the wait again");
  assert.equal(quiet().length, 1);

  goQuiet(); // nothing for 45 seconds, and no error either
  assert.deepEqual([sources.length, sources[0].closed, sources[1].url], [2, true, "/events"]);
  p._report({ id: 3, label: "Welcome" });
  assert.equal(posted.length, 1, "it does not say it is there");

  goQuiet(); // still nothing: try again
  assert.equal(sources.length, 3);

  sources[2].onmessage({ data: "{}" });
  assert.deepEqual([posted.length, posted.at(-1)], [2, ["/now", { item: 3, label: "Welcome" }]], "heard again, it says so at once");
});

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
    p.current = { el, item: { id: 7 } };
    p._watchVideo(el);
    if (fails === "error") el.sgBroke();
    else for (let i = 0; i < 3; i++) timers.find((t) => t.every).f();
    fire();
    assert.equal(moved, 1, fails);
    assert.deepEqual([...p.skipped], [7]);
  }
});

// #1222: what Relay can know from the reports. It is why the setup guide sends the operator to look at the screen.
test("beside a working slide, a web page that is skipped is named as such, and one that loads counts as showing", () => {
  for (const reached of [false, true]) {
    const { player, posted, fire } = load();
    const p = player({ nowUrl: "/now" });
    const layer = () => ({ style: {}, appendChild() {}, innerHTML: "", offsetWidth: 0 });
    Object.assign(p, { layers: [layer(), layer()], front: 0, index: -1, failures: 0, images: {}, showing: null, _clear: () => {},
      items: [{ id: 1, type: "image", label: "Welcome", duration_s: 10 }, { id: 2, type: "page", label: "Menu", duration_s: 10, probe: "x" }] });
    // Only the drawing is stood in for: a page that is reached is done when its frame loads, and a frame that shows an error
    // page or a refusal loads too.
    p._element = (item, done) => done(item.type === "image" || reached ? { parentNode: null } : null);
    p.next();
    for (let i = 0; i < 12; i++) fire();
    const said = new Set(posted.map(([, body]) => body.label));
    assert.deepEqual([...said], reached ? ["Welcome", "Menu"] : ["Welcome"]);
    assert.deepEqual(posted.at(-1)[1].skipped, reached ? undefined : [2]);
    assert.ok(posted.length > 2, "and the screen goes on being seen");
    p._element = (item, done) => done({ parentNode: null });
    for (let i = 0; i < 12; i++) fire();
    assert.equal(posted.at(-1)[1].skipped, undefined, "until it plays");
  }
});

test("a page that refuses to be framed is never put on the screen", () => {
  const { player } = load();
  const got = [];
  player()._element({ id: 2, type: "page", url: "https://a.test/", refused: true }, (el) => got.push(el));
  assert.deepEqual(got, [null]);
});

test("a frame the app says failed is left, and not tried again for a while", () => {
  const { player, posted } = load();
  const p = player({ nowUrl: "/now" });
  const item = { id: 2, type: "page", label: "Menu", url: "https://a.test/menu" };
  let moved = 0, failed = 0;
  p.next = () => { moved += 1; };
  p._playable = () => [0, 1];
  const frame = { src: "https://a.test/menu", sgFailed: () => { failed += 1; } };
  Object.assign(p, { showing: item, current: { item, el: frame }, layers: [{}, {}], front: 0 });
  p.frameFailed("https://ads.test/inside-the-page");
  frame.contentWindow = { length: 1 };
  p.frameFailed(null);
  assert.equal(moved, 0, "something inside the page is the page's own business");
  frame.contentWindow.length = 0;
  p.frameFailed(null);
  assert.equal(moved, 1, "its own frame was refused");
  moved = 0;
  p.frameFailed("https://a.test/menu");
  assert.deepEqual([moved, failed, posted.at(-1)[1].skipped], [1, 0, [2]]);
  const got = [];
  p._element(item, (el) => got.push(el));
  assert.deepEqual(got, [null]);

  // Still loading behind the item before it: that one stays up.
  Object.assign(p, { current: { item: { id: 1 }, el: {} }, layers: [{}, { firstChild: frame }] });
  p.frameFailed("https://a.test/menu");
  assert.deepEqual([moved, failed], [1, 1]);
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
