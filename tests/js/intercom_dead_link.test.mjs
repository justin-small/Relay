/*
 * The remote phone and the talkback reading page against a link that says nothing: the phone keeps its socket alive,
 * and the reader opens its stream again.
 *
 * Run: node --test tests/js/*.test.mjs
 */

import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { load, settle } from "./intercom_page.mjs";

describe("the remote phone", () => {
  it("pings while it is connected, so Relay does not drop it", (t) => {
    t.mock.timers.enable({ apis: ["setTimeout", "setInterval", "Date"] });
    const p = load("../../app/modules/intercom_remote/static/phone.js", { stored: { "relay-remote-credential": "c".repeat(43) } });
    p.socket().hear({ type: "welcome", channels: [] });
    t.mock.timers.tick(50000);
    assert.equal(p.socket().types().filter((x) => x === "ping").length, 2);
  });
});

describe("the talkback reading page", () => {
  it("opens the stream again when the heartbeats stop", async (t) => {
    t.mock.timers.enable({ apis: ["setTimeout"] });
    const streams = [];
    // The harness makes an element the first time it is asked for: the page's picker needs replaceChildren.
    const withChildren = (e) => Object.assign(e, { replaceChildren: () => {}, querySelectorAll: () => [] });
    const relayUI = {
      el: () => ({}),
      api: async () => ({ lanes: [{ id: "talkback", name: "Talkback" }] }),
      stream: (_url, on) => { const s = { on, closed: false, close() { this.closed = true; } }; streams.push(s); return s; },
    };
    // With no data-tab the page opens by itself, after the harness has had no chance to add to its elements.
    const p = load("../../app/modules/talkback/static/viewer.js", { extra: { relayUI } });
    for (const id of ["tbvLines", "tbvSay", "tbvLane"]) withChildren(p.$(id));
    await settle();
    assert.equal(streams.length, 1);
    t.mock.timers.tick(30000);
    streams[0].on.message({ data: JSON.stringify({ type: "heartbeat" }) });
    t.mock.timers.tick(30000);
    assert.equal(streams.length, 1, "a heartbeat keeps it");
    t.mock.timers.tick(10000);
    assert.deepEqual([streams.length, streams[0].closed, p.$("tbvState").textContent], [2, true, "Reconnecting…"]);
  });
});
