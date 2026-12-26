// The stage timer's confidence screen (#1234): what it shows while Relay cannot be heard, when it can again, and after a restart.
// The real relay-ui.js, clock.js and screen.js, with a stand-in page, clock and EventSource.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const START = 1_800_000_000; // seconds

function screen() {
  const byId = {}, streams = [], timers = new Map(), ticks = [];
  let ms = START * 1000, serial = 0;
  const node = () => ({ textContent: "", hidden: false, dataset: {}, style: { setProperty() {} }, scrollHeight: 0, clientHeight: 0 });
  const main = node();
  class EventSource {
    constructor(url) { Object.assign(this, { url, readyState: 0, closed: false }); streams.push(this); }
    close() { this.closed = true; this.readyState = 2; }
    drop() { this.readyState = 0; this.onerror(); }
    refuse() { this.readyState = 2; this.onerror(); }
    say(m) { this.onmessage({ data: JSON.stringify(m) }); }
  }
  const win = {
    document: { getElementById: (id) => (byId[id] ||= node()), querySelector: () => main, body: node(), documentElement: node() },
    EventSource, innerWidth: 1920, innerHeight: 1080,
    Date: { now: () => ms },
    setTimeout: (f, wait) => { timers.set(++serial, { f, at: ms + wait }); return serial; },
    clearTimeout: (id) => timers.delete(id),
    setInterval: (f) => ticks.push(f),
    localStorage: { getItem: () => null, setItem() {} },
  };
  win.window = win;
  vm.createContext(win);
  for (const file of ["static/relay-ui.js", "modules/stage_timer/static/clock.js", "modules/stage_timer/static/screen.js"]) {
    vm.runInContext(readFileSync(new URL("../../app/" + file, import.meta.url), "utf8"), win);
  }
  for (const id of ["label", "clock", "message", "link"]) byId[id] ||= node(); // as screen.html has them
  const wait = (seconds) => {
    for (let i = 0; i < seconds; i++) {
      ms += 1000;
      for (const [id, t] of [...timers]) if (t.at <= ms && timers.delete(id)) t.f();
      ticks.forEach((f) => f());
    }
  };
  const shows = () => ({ clock: byId.clock.textContent, message: byId.message.hidden ? null : byId.message.textContent,
    link: byId.link.hidden ? null : byId.link.textContent, state: main.dataset.link });
  const state = (more) => ({ type: "stage", kind: "down", label: "", running: false, at: null, held: 0, total: 0, warn: 120, alert: 30,
    message: null, run: 1, server_time: ms / 1000, ...more });
  return { streams, ticks, wait, shows, state, open: () => streams.filter((s) => !s.closed) };
}

const LOST = "Not hearing from Relay. This may be out of date.";
const sermon = { running: true, at: START + 600, held: 600, total: 600, label: "Sermon" };

test("a dropped link says so at once, and the clock is counted on; heard again, it is the same clock", () => {
  const s = screen();
  s.streams[0].say(s.state({ ...sermon, message: { text: "Slow down", until: null } }));
  assert.deepEqual(s.shows(), { clock: "10:00", message: "Slow down", link: null, state: undefined });
  s.wait(10);
  s.streams[0].drop();
  assert.deepEqual(s.shows(), { clock: "9:50", message: "Slow down", link: LOST, state: "lost" });
  s.wait(5);
  assert.equal(s.shows().clock, "9:45");
  s.streams[0].say(s.state(sermon)); // the browser's own retry; the message was cleared meanwhile
  assert.deepEqual(s.shows(), { clock: "9:45", message: null, link: null, state: undefined });
  assert.deepEqual([s.open().length, s.ticks.length], [1, 1], "one link and one thing counting");
});

test("a message with a time goes when its time is up, with or without Relay", () => {
  const s = screen();
  s.streams[0].say(s.state({ ...sermon, message: { text: "Wrap up", until: START + 15 } }));
  s.streams[0].drop();
  s.wait(14);
  assert.equal(s.shows().message, "Wrap up");
  s.wait(1);
  assert.deepEqual([s.shows().message, s.shows().clock, s.shows().state], [null, "9:45", "lost"]);
});

test("a link that dies without an error is noticed and opened again, never beside the old one", () => {
  const s = screen();
  assert.match(s.streams[0].url, /ping=1/);
  s.streams[0].say(s.state(sermon));
  for (let i = 0; i < 6; i++) { s.wait(10); s.streams[0].say({ type: "ping" }); }
  assert.deepEqual([s.shows().state, s.streams.length], [undefined, 1], "a heartbeat is enough");
  s.wait(24);
  assert.equal(s.shows().state, undefined);
  s.wait(1);
  assert.deepEqual([s.shows().link, s.streams.length, s.open().length], [LOST, 2, 1]);
  s.streams[0].say(s.state({ ...sermon, at: START + 9999 })); // the old one speaks up late
  assert.deepEqual([s.shows().clock, s.shows().state], ["8:35", "lost"]);
  s.streams[1].say(s.state(sermon));
  assert.deepEqual([s.shows().clock, s.shows().link, s.ticks.length], ["8:35", null, 1]);
});

test("a refused link is asked again, one at a time", () => {
  const s = screen();
  s.streams[0].refuse();
  assert.equal(s.shows().link, "Not hearing from Relay.", "with no clock yet there is nothing to be out of date");
  for (let i = 0; i < 15; i++) { s.wait(3); assert.ok(s.open().length <= 1); s.open()[0]?.refuse(); }
  assert.ok(s.streams.length > 5);
});

test("after a restart the clock is cleared and the screen says why, until a clock is set", () => {
  const s = screen();
  s.streams[0].say(s.state(sermon));
  s.streams[0].drop();
  s.wait(8);
  s.streams[0].say(s.state({ run: 2 }));
  const cleared = { clock: "0:00", message: null, link: "Relay restarted and cleared the clock.", state: "cleared" };
  assert.deepEqual(s.shows(), cleared);
  s.streams[0].drop(); // and a break after that does not lose the reason
  assert.equal(s.shows().state, "lost");
  s.streams[0].say(s.state({ run: 3 }));
  assert.deepEqual(s.shows(), cleared);
  s.streams[0].say(s.state({ run: 3, held: 300, total: 300 }));
  assert.deepEqual(s.shows(), { clock: "5:00", message: null, link: null, state: undefined });
});

test("a restart says nothing when there was no clock to lose, or it is already set again", () => {
  const s = screen();
  s.streams[0].say(s.state());
  s.streams[0].say(s.state({ run: 2 }));
  assert.equal(s.shows().link, null);
  s.streams[0].say(s.state({ run: 2, ...sermon }));
  s.streams[0].say(s.state({ run: 3, held: 60, total: 60 }));
  assert.equal(s.shows().link, null);
  s.streams[0].say(s.state({ run: 3 })); // set to nothing by the operator, with no restart
  assert.equal(s.shows().link, null);
});
