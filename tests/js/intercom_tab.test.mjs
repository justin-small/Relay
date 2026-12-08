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
  constructor() { this.localParticipant = { publishTrack: async () => {} }; this.remoteParticipants = new Map(); }
  on() {}
  async connect() { Room.joined++; }
  disconnect() {}
}
const LivekitClient = {
  Room, RoomEvent: {}, Track: { Source: {} },
  LocalAudioTrack: class { constructor(t) { this.mediaStreamTrack = t; } },
};

async function open(t, stored = { [CRED]: "c".repeat(43) }) {
  t.mock.timers.enable({ apis: ["setTimeout", "setInterval", "Date"], now: 1000 });   // 0 is "not talking"
  Room.joined = 0;
  const p = load("../../app/modules/intercom/static/crew.js", { stored, extra: { LivekitClient } });
  await settle();
  return p;
}
async function welcome(p, extra = {}) {
  p.socket().hear({ type: "welcome", channels: [{ ...channel }], activity: {}, production: "", ...extra });
  await settle();
}
const tokens = (p) => p.socket().sent.filter((m) => m.type === "token").length;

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
    const p = await open(t);
    await welcome(p);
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
