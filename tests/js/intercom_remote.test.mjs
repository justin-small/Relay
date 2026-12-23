/*
 * The remote phone page (#862, #863): the real script against a stand-in browser and Relay.
 *
 * Run: node --test tests/js/*.test.mjs
 */

import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { load, settle } from "./intercom_page.mjs";

const KEY = "relay-remote-credential";
const channel = { id: 1, name: "Main", can_listen: 1, can_talk: 1, listen_selected: 0, talk_selected: 1, volume: 40 };

class Peer {
  constructor() { this.connectionState = "connected"; this.localDescription = { sdp: "v=0" }; }
  addTransceiver() { return { mid: "0" }; }
  async createOffer() { return {}; }
  async createAnswer() { return {}; }
  async setLocalDescription() {}
  async setRemoteDescription() {}
  addEventListener() {}
  removeEventListener() {}
  close() {}
}

function open(t) {
  t.mock.timers.enable({ apis: ["setTimeout", "setInterval", "Date"] });
  return load("../../app/modules/intercom_remote/static/phone.js", { stored: { [KEY]: "c".repeat(43) }, extra: { RTCPeerConnection: Peer } });
}
const welcome = (p) => p.socket().hear({ type: "welcome", channels: [{ ...channel }] });
// Relay's side of connecting audio, one reply to each request as it arrives.
async function answer(p) {
  const replies = { "cf.open": { type: "cf.session", sessionId: "s" }, "cf.push": { type: "cf.pushed" }, "cf.pull": { type: "cf.pulled" } };
  const sock = p.socket();
  for (let i = sock.answered || 0; ; i++) {
    await settle();
    if (i >= sock.sent.length) { sock.answered = i; return; }
    if (replies[sock.sent[i].type]) sock.hear(replies[sock.sent[i].type]);
  }
}
const count = (sock, type) => sock.types().filter((x) => x === type).length;
const boxes = (p) => p.$("chs").children[0].children.filter((c) => c.tagName === "LABEL").map((l) => l.children[0]);

describe("the talk button", () => {
  it("opens the microphone only on a grant and says why not otherwise", async (t) => {
    const p = open(t);
    welcome(p);
    p.$("go").onclick();
    await answer(p);
    p.$("ptt").fire("pointerdown");
    assert.deepEqual([p.$("ptt").disabled, p.socket().types().includes("talk.request")], [true, false], "not before the microphone is in the rooms");
    assert.equal(p.$("msg").textContent, "Audio connected. Getting Talk ready…");
    p.socket().hear({ type: "cf.talk_ready" });
    assert.deepEqual([p.$("ptt").disabled, p.$("msg").textContent], [false, "Audio connected."]);
    p.$("ptt").fire("pointerdown");
    assert.equal(p.track.enabled, false);
    p.socket().hear({ type: "talk.queued", channel: 1, position: 2 });
    assert.equal(p.$("ptt").textContent, "Waiting · you're 2nd in line");
    p.socket().hear({ type: "talk.granted", channel: 1 });
    assert.deepEqual([p.$("ptt").textContent, p.track.enabled], ["Talking", true]);
    p.socket().hear({ type: "talk.preempted", channel: 1, by: "Director" });
    assert.deepEqual([p.$("ptt").textContent, p.track.enabled], ["Cut off · Director has priority", false]);
    p.socket().hear({ type: "talk.denied", channel: 1, reason: "muted" });
    assert.equal(p.$("ptt").textContent, "Muted by an operator");
  });
});

describe("audio", () => {
  it("comes back by itself after the link does", async (t) => {
    const p = open(t);
    welcome(p);
    p.$("go").onclick();
    await answer(p);
    p.socket().end(4503);
    t.mock.timers.tick(1000);
    welcome(p);
    await answer(p);
    assert.equal(p.sockets.length, 2);
    assert.equal(count(p.socket(), "cf.open"), 1);
  });
  it("is connected again when the channels change, and a choice keeps the volume", async (t) => {
    const p = open(t);
    welcome(p);
    p.$("go").onclick();
    await answer(p);
    const [listen] = boxes(p);
    listen.checked = true;
    listen.onchange();
    await answer(p);
    assert.equal(p.socket().sent.find((m) => m.type === "choice").volume, 40);
    assert.equal(count(p.socket(), "cf.open"), 2);
    assert.equal(count(p.socket(), "cf.pull"), 1);
    p.socket().hear({ type: "config", channels: [{ ...channel, can_talk: 0 }] });
    await answer(p);
    assert.equal(count(p.socket(), "cf.open"), 3, "a right taken away too");
  });
  it("still listens when the microphone is refused", async (t) => {
    const p = open(t);
    p.page.navigator.mediaDevices.getUserMedia = async () => { throw new Error("NotAllowedError"); };
    p.socket().hear({ type: "welcome", channels: [{ ...channel, listen_selected: 1 }] });
    p.$("go").onclick();
    await answer(p);
    assert.deepEqual([count(p.socket(), "cf.push"), count(p.socket(), "cf.pull")], [0, 1]);
    assert.match(p.$("msg").textContent, /^Listening only/);
  });
  it("is not connected by a choice made before Connect audio", async (t) => {
    const p = open(t);
    welcome(p);
    const [listen] = boxes(p);
    listen.checked = true;
    listen.onchange();
    await settle();
    assert.equal(count(p.socket(), "cf.open"), 0);
  });
});

describe("sign out", () => {
  it("tells Relay, and keeps trying until Relay has heard", async (t) => {
    const p = open(t);
    welcome(p);
    p.$("out").onclick();
    assert.equal(p.page.localStorage.getItem(KEY), null);
    p.socket().end(4503);               // the church cannot be reached
    t.mock.timers.tick(5000);
    const sock = p.socket();
    sock.onopen();
    sock.hear({ type: "welcome" });
    assert.deepEqual(sock.types(), ["hello", "signout"]);
    sock.end(4403);
    t.mock.timers.tick(60000);
    assert.equal(p.sockets.at(-1), sock, "done");
    assert.equal(p.page.localStorage.getItem("relay-remote-signing-out"), null);
  });
});
