// The Alert events page: the last delivery error is drawn, and a test is not sent by settings that are not saved.
import { test } from "node:test";
import assert from "node:assert/strict";
import { element, load, settle } from "./intercom_page.mjs";

async function open(cfg) {
  const calls = [];
  const fetch = async (url) => { calls.push(url); return { ok: true, json: async () => ({ ok: true, detail: "A test event was sent." }) }; };
  const ids = new Map();
  const $ = (id) => { if (!ids.has(id)) ids.set(id, element()); return ids.get(id); };
  const document = { getElementById: $, addEventListener: () => {}, body: element("body") };
  load("../../app/modules/alert_events/static/alertevents.js", {
    extra: { document, fetch, relayUI: { can: () => true }, RelayAdmin: { $, api: async () => cfg } },
  });
  await settle();
  return { $, calls };
}
const cfg = (last_error) => ({ webhook: { enabled: true, url: "http://a" }, osc: { enabled: false }, last_error });

test("the last delivery error is on the page", async () => {
  const { $ } = await open(cfg("The webhook could not be reached."));
  assert.equal($("aeErr").textContent, "The webhook could not be reached.");
  assert.equal($("aeErr").hidden, false);
});

test("a changed form is saved before it is tested", async () => {
  const { $, calls } = await open(cfg(""));
  $("page-alertevents").fire("input");
  $("aeTest").fire("click");
  await settle();
  assert.equal($("aeErr").textContent, "Save first.");
  assert.deepEqual(calls, []);
});
