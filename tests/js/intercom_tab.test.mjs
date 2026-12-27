/*
 * The Intercom tab itself (#863, #866, #873, #874): the real script against a stand-in browser and server.
 *
 * Run: node --test tests/js/*.test.mjs
 */

import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { load, settle } from "./intercom_page.mjs";

const CRED = "relay-intercom-credential";
const channel = { id: 1, name: "Main", colour: "", can_listen: 1, can_talk: 1, listen_selected: 1, talk_selected: 1, volume: 100 };

class Room {
  constructor() {
    this.published = [];
    this.refuse = Room.refuse;
    this.handlers = {};
    this.localParticipant = {
      publishTrack: async (t) => {
        if (this.refuse) { this.refuse--; throw new Error("not allowed to publish"); }
        this.published.push(t);
      },
      unpublishTrack: async (t) => { this.published = this.published.filter((p) => p !== t); },
    };
    this.remoteParticipants = new Map();
    Room.all.push(this);
  }
  on(name, f) { this.handlers[name] = f; }
  async connect() { Room.joined++; }
  disconnect() {}
}
const LivekitClient = {
  Room, RoomEvent: { ParticipantPermissionsChanged: "permissions", SignalReconnecting: "resuming", Reconnected: "back" }, Track: { Source: {} },
  LocalAudioTrack: class { constructor(t) { this.mediaStreamTrack = t; } },
};

async function open(t, stored = { [CRED]: "c".repeat(43) }) {
  t.mock.timers.enable({ apis: ["setTimeout", "setInterval", "Date"], now: 1000 });   // 0 is "not talking"
  Room.joined = 0; Room.all = []; Room.refuse = 0;
  const p = load("../../app/modules/intercom/static/crew.js", { stored, extra: { LivekitClient } });
  await settle();
  return p;
}
async function welcome(p, extra = {}) {
  p.socket().hear({ type: "welcome", channels: [{ ...channel }], activity: {}, production: "", ...extra });
  p.socket().hear({ type: "pong" });   // the page pings as it is welcomed
  await settle();
}
const tokens = (p) => p.socket().sent.filter((m) => m.type === "token").length;
const sent = (p, type) => p.socket().sent.filter((m) => m.type === type).length;
const hear = async (p, m) => { p.socket().hear(m); await settle(); };

/** A welcomed page that is in its channel's room. */
async function joined(t) {
  const p = await open(t);
  await welcome(p);
  await hear(p, { type: "token", channel: 1, token: "x" });
  return p;
}
const hold = async (p) => { p.$("icTalk").fire("pointerdown", { preventDefault() {}, pointerId: 1 }); await settle(); };
const up = (p, name = "pointerup") => p.$("icTalk").fire(name, { pointerId: 1 });

describe("no audio", () => {
  it("never says Talking after the token was refused", async (t) => {
    const p = await open(t);
    await welcome(p);
    await hear(p, { type: "error", for: "token", channel: 1, text: "The intercom server is not running." });
    assert.equal(p.$("icLocal").textContent, "No audio: the intercom server is not running");
    await hold(p);
    await hear(p, { type: "talk.granted", channel: 1 });
    assert.equal(p.$("icTalk").textContent, "No audio");
  });
  it("says so when the server could not open the microphone", async (t) => {
    const p = await joined(t);
    await hold(p);
    await hear(p, { type: "talk.granted", channel: 1 });
    await hear(p, { type: "talk.released", channel: 1, reason: "no_audio" });
    assert.equal(p.$("icTalk").textContent, "No audio: your microphone could not be opened");
  });
});

describe("the microphone", () => {
  it("is published again when it is unplugged", async (t) => {
    const p = await joined(t);
    const [room] = Room.all;
    const [first] = room.published;
    p.track.onended();
    await settle();
    assert.equal(room.published.length, 1);
    assert.notEqual(room.published[0], first);
  });
  it("is published once Relay allows it, after a refusal", async (t) => {
    const p = await open(t);
    Room.refuse = 1;
    await welcome(p);
    await hear(p, { type: "token", channel: 1, token: "x" });
    const [room] = Room.all;
    assert.equal(room.published.length, 0);
    room.handlers.permissions();
    await settle();
    assert.equal(room.published.length, 1);
  });
});

describe("letting go", () => {
  it("keeps a latch when the pointer leaves Talk", async (t) => {
    const p = await joined(t);
    p.$("icLatch").fire("click");
    await settle();
    await hear(p, { type: "talk.granted", channel: 1 });
    up(p, "pointerleave");
    assert.equal(sent(p, "talk.release"), 0);
  });
  it("releases a held key when the window loses focus or is hidden", async (t) => {
    const p = await joined(t);
    const key = async () => { p.$("icTalk").fire("keydown", { key: "Enter" }); await settle(); };
    await key();
    p.page.fire("blur");
    assert.equal(sent(p, "talk.release"), 1);
    await key();
    p.document.hidden = true;
    p.document.fire("visibilitychange");
    assert.equal(sent(p, "talk.release"), 2);
  });
});

describe("a talk that was not given or was taken away", () => {
  for (const [message, label] of [
    [{ type: "talk.denied", reason: "muted" }, "Muted by an operator"],
    [{ type: "talk.preempted", by: "Ben" }, "Cut off · Ben has priority"],
    [{ type: "talk.released", reason: "released_by_operator" }, "Released by an operator"],
  ]) {
    it(`says ${message.type} on the button and ends the latch`, async (t) => {
      const p = await joined(t);
      await hold(p);
      await hear(p, { ...message, channel: 1 });
      assert.equal(p.$("icTalk").textContent, label);
      up(p);
      p.$("icLatch").fire("click");
      await settle();
      await hear(p, { ...message, channel: 1 });
      p.$("icLatch").fire("click");
      await settle();
      assert.equal(sent(p, "talk.request"), 3);
    });
  }
});

describe("joining a channel", () => {
  it("asks again after a refusal", async (t) => {
    const p = await open(t);
    await welcome(p);
    assert.equal(tokens(p), 1);
    p.socket().hear({ type: "error", for: "token", channel: 1, text: "LiveKit is starting." });
    t.mock.timers.tick(2000);
    assert.equal(tokens(p), 2);
  });
  it("asks again when nothing answers", async (t) => {
    const p = await open(t);
    await welcome(p);
    t.mock.timers.tick(10000);
    t.mock.timers.tick(2000);
    assert.equal(tokens(p), 2);
    p.socket().hear({ type: "token", channel: 1, token: "x" });
    await settle();
    assert.equal(Room.joined, 1);
    t.mock.timers.tick(60000);
    assert.equal(tokens(p), 2, "joined: nothing left to ask for");
  });
  it("asks again on the next socket when the first dropped before the reply", async (t) => {
    const p = await open(t);
    await welcome(p);
    p.socket().end(1006);
    t.mock.timers.tick(1000);
    t.mock.timers.tick(1000);
    await settle();
    await welcome(p);
    assert.equal(p.sockets.length, 2);
    assert.equal(tokens(p), 1);
  });
});

describe("audio that is not there yet", () => {
  it("is not called connected until the channel is joined", async (t) => {
    const p = await open(t);
    await welcome(p);
    assert.equal(p.$("icLocal").textContent, "Local: connecting audio…");
    await hear(p, { type: "token", channel: 1, token: "x" });
    assert.match(p.$("icLocal").textContent, /^Local: connected/);
  });
  it("says a room lost its server, until it is back", async (t) => {
    const p = await joined(t);
    Room.all[0].handlers.resuming();
    assert.equal(p.$("icLocal").textContent, "No audio: reconnecting to the intercom server");
    Room.all[0].handlers.back();
    assert.match(p.$("icLocal").textContent, /^Local: connected/);
  });
  it("is joined again at once when the network comes back, not when the old room gives up", async (t) => {
    for (const lost of [true, false]) {
      const p = await joined(t);
      if (lost) Room.all[0].handlers.resuming();
      p.socket().end(1006);
      t.mock.timers.tick(1000);
      t.mock.timers.tick(1000);
      await settle();
      await welcome(p);
      assert.equal(tokens(p), lost ? 1 : 0, "a room that was never lost is kept");
      t.mock.timers.reset();
    }
  });
});

describe("a link that dies without closing", () => {
  it("is taken for dead 8 s after a ping nothing answers, and reconnected", async (t) => {
    const p = await joined(t);
    t.mock.timers.tick(25000);           // the next ping
    t.mock.timers.tick(8000);
    assert.equal(p.$("icLocal").textContent, "Local: offline");
    t.mock.timers.tick(1000);
    await settle();
    assert.equal(p.sockets.length, 2);
  });
});

describe("latch", () => {
  it("works on the next tap after the time limit", async (t) => {
    const p = await open(t);
    await welcome(p);
    const asks = () => p.socket().sent.filter((m) => m.type === "talk.request").length;
    p.$("icLatch").fire("click");
    await settle();
    p.socket().hear({ type: "talk.granted", channel: 1 });
    p.socket().hear({ type: "talk.released", channel: 1, reason: "latch_limit" });
    p.$("icLatch").fire("click");
    await settle();
    assert.equal(asks(), 2);
  });
});

describe("the talk timer", () => {
  it("counts while a lease is held and goes when it is let go", async (t) => {
    const p = await joined(t);
    p.$("icTalk").fire("pointerdown");
    await settle();
    p.socket().hear({ type: "talk.granted", channel: 1 });
    assert.equal(p.$("icTalk").textContent, "Talking · 0:00");
    t.mock.timers.tick(65000);
    assert.equal(p.$("icTalk").textContent, "Talking · 1:05");
    p.$("icTalk").fire("pointerup");
    assert.equal(p.$("icTalk").textContent, "Hold to talk");
  });
});

describe("a second tab", () => {
  it("stops reconnecting, says why, and takes it back only when asked", async (t) => {
    const p = await open(t);
    await welcome(p);
    p.socket().end(4409);
    t.mock.timers.tick(60000);
    await settle();
    assert.equal(p.sockets.length, 1);
    assert.equal(p.$("icStopText").textContent, "The intercom is open in another tab.");
    p.$("icStopGo").fire("click");
    await settle();
    assert.equal(p.sockets.length, 2);
  });
});

describe("a phone somebody signed out", () => {
  it("stays off, with no new credential, until its user asks", async (t) => {
    let made = 0;
    const fetch = async () => { made++; return { status: 200, ok: true, json: async () => ({ credential: "n".repeat(43) }) }; };
    t.mock.timers.enable({ apis: ["setTimeout", "setInterval", "Date"] });
    const p = load("../../app/modules/intercom/static/crew.js", { stored: { [CRED]: "c".repeat(43) }, extra: { LivekitClient, fetch } });
    await settle();
    await welcome(p);
    p.socket().end(4403);
    t.mock.timers.tick(60000);
    await settle();
    assert.deepEqual([p.sockets.length, made], [1, 0]);
    assert.equal(p.page.localStorage.getItem(CRED), null);
    assert.equal(p.$("icStopGo").textContent, "Sign in again");
    p.$("icStopGo").fire("click");
    await settle();
    assert.deepEqual([p.sockets.length, made], [2, 1]);
  });
});

describe("the remote chip", () => {
  it("is hidden until Relay says remote crew can come in, and follows the link", async (t) => {
    const p = await open(t);
    await welcome(p);
    assert.equal(p.$("icRemote").hidden, true);
    p.socket().hear({ type: "remote", online: true });
    assert.deepEqual([p.$("icRemote").hidden, p.$("icRemote").textContent], [false, "Remote: online"]);
    p.socket().hear({ type: "remote", online: false });
    assert.equal(p.$("icRemote").textContent, "Remote: offline");
    p.socket().hear({ type: "remote", online: null });
    assert.equal(p.$("icRemote").hidden, true);
  });
});
