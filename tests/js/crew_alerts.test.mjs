// The crew page's notifications switch: what the browser holds is checked against what Relay holds.
import { test } from "node:test";
import assert from "node:assert/strict";
import { load, settle } from "./intercom_page.mjs";

const KEY = Buffer.from([4, 1, 2, 3]).toString("base64url");

function crew(madeFor) {
  const posted = [], made = [];
  const sub = (key, endpoint) => ({ options: { applicationServerKey: new Uint8Array(key).buffer }, toJSON: () => ({ endpoint }), unsubscribe: async () => true });
  let held = sub(madeFor, "old");
  const pushManager = {
    getSubscription: async () => held,
    subscribe: async (o) => { made.push(Array.from(o.applicationServerKey)); held = sub(o.applicationServerKey, "new"); return held; },
  };
  const fetch = async (path, o = {}) => {
    if (path === "/crew/api/push/key") return { ok: true, json: async () => ({ key: KEY }) };
    if (path === "/crew/api/push") { posted.push(JSON.parse(o.body).endpoint); return { ok: true, json: async () => ({ subscribed: true }) }; }
    return { ok: false, status: 404, json: async () => ({}) };
  };
  const Notification = { permission: "granted" };
  const page = load("../../app/modules/crew/static/crew.js", { extra: {
    fetch, Notification, PushManager: {}, atob, RELAY_CREW: { plan: false }, history: {}, setInterval: () => 0,
    location: { hash: "", pathname: "/crew", reload: () => {} },
    navigator: { onLine: true, serviceWorker: { register: async () => {}, ready: Promise.resolve({ pushManager }) } },
    relayUI: { el: () => ({ append: () => {}, addEventListener: () => {}, classList: { add: () => {} } }) },
  } });
  return { ...page, posted, made };
}

const done = async () => { for (let i = 0; i < 5; i++) await settle(); };

test("a subscription Relay may not have is sent to it again", async () => {
  const p = crew([4, 1, 2, 3]);
  await done();
  assert.deepEqual(p.posted, ["old"]);
  assert.deepEqual(p.made, []);
  assert.equal(p.$("crAlertsBtn").checked, true);
});

test("a subscription made for another key is made again", async () => {
  const p = crew([4, 9, 9, 9]);
  await done();
  assert.deepEqual(p.made, [[4, 1, 2, 3]]);
  assert.deepEqual(p.posted, ["new"]);
  assert.equal(p.$("crAlertsBtn").checked, true);
});
