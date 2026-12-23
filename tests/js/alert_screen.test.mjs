// The browser alert screen: an older alert comes back when a newer one ends, and a missed end does not flash for ever.
import { test } from "node:test";
import assert from "node:assert/strict";
import { load } from "./intercom_page.mjs";

function screen() {
  const timers = new Map();
  let n = 0, stream = null;
  class EventSource {
    constructor() { stream = this; }
    close() {}
  }
  const page = load("../../app/static/alert-screen.js", { extra: {
    EventSource,
    setTimeout: (f, ms) => { timers.set(++n, { f, ms }); return n; },
    clearTimeout: (id) => timers.delete(id),
  }, data: { alert: "Booth TV" }, first: ["../../app/static/relay-ui.js"] });
  const send = (msg) => stream.onmessage({ data: JSON.stringify(msg) });
  const fire = () => [...timers.values()].forEach((t) => t.f());
  return { ...page, send, fire, timers };
}
const alert = (id, from, ends_in_s = 60) => ({ type: "alert", id, from, to: "Booth", ends_in_s, level: "urgent" });

test("the older alert shows again when the newer one ends", () => {
  const p = screen();
  p.send(alert("a", "Ann"));
  p.send(alert("b", "Bo"));
  p.send({ type: "alert_end", id: "b" });
  assert.equal(p.$("alertFlash").hidden, false);
  assert.equal(p.$("alertFrom").textContent, "Ann");
});

test("an alert whose end never arrives comes down on its own", () => {
  const p = screen();
  p.send(alert("a", "Ann", 1));
  assert.deepEqual([...p.timers.values()].map((t) => t.ms), [6000]);
  p.fire();
  assert.equal(p.$("alertFlash").hidden, true);
});

test("on reconnect, whatever Relay no longer lists is taken down", () => {
  const p = screen();
  p.send(alert("a", "Ann"));
  p.send({ type: "screen_sync", alerts: [], messages: [] });
  assert.equal(p.$("alertFlash").hidden, true);
});
