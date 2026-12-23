// Where the phone looks when what answers at Relay's address shows the wrong certificate (apps/mobile/src/data/relay.ts).
// The native pinned connection and the phone's keychain are the seams stood in for; relay.ts itself runs as written.
import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { test } from "node:test";

const stubs = {
  "expo-file-system": "export const File = null; export const Paths = null;",
  "expo-secure-store": `export const WHEN_UNLOCKED_THIS_DEVICE_ONLY = 1;
    export async function getItemAsync() { return null; }
    export async function setItemAsync(_key, value) { globalThis.phone.kept = JSON.parse(value); }
    export async function deleteItemAsync() {}`,
  "../../modules/relay-pinned-http": "export default { request: (o) => globalThis.phone.request(o) };",
  "./keychain": `export async function keepItem(_key, value) { globalThis.phone.kept = JSON.parse(value); }
    export async function rekeep() {}`,
  "./agent":"export async function userAgent() { return 'test'; }",
  "./demo": "export const demoAnswer = null, demoFile = null, resetDemo = null;",
};

registerHooks({
  resolve(specifier, context, next) {
    return specifier in stubs ? { url: `stub:${specifier}`, shortCircuit: true } : next(specifier, context);
  },
  load(url, context, next) {
    return url.startsWith("stub:")
      ? { format: "module", source: stubs[url.slice(5)], shortCircuit: true }
      : next(url, context);
  },
});

const { call, learnOutside, trustFor } = await import("../../apps/mobile/src/data/relay.ts");

const CERT = "a".repeat(64);
const KEY = "b".repeat(64);
const HOME = "https://192.0.2.10:8443";
const LOCAL = "https://relay.local:8443";
const AWAY = "https://relay.example.org/remote-app";

const session = (more) => ({ origin: HOME, fingerprint: CERT, cookie: "relay_admin=x", ...more });

/** What answers at each address: "ok", "mismatch" or "down" (the default), or a body to give back. */
function network(places) {
  const sent = [];
  globalThis.phone = {
    kept: null,
    async request({ url, method = "GET", fingerprint }) {
      const origin = Object.keys(places).find((o) => url.startsWith(`${o}/`));
      const there = places[origin] ?? "down";
      if (there === "down") throw Object.assign(new Error("down"), { code: "ERR_NETWORK" });
      if (there === "mismatch") throw Object.assign(new Error("cert"), { code: "ERR_CERT_CHANGED" });
      sent.push({ url, method, fingerprint });
      return { status: 200, headers: {}, body: JSON.stringify(there === "ok" ? { ok: true } : there) };
    },
  };
  return sent;
}

test("a change refused by a wrong certificate is sent again to the .local name", async () => {
  const sent = network({ [HOME]: "mismatch", [LOCAL]: "ok" });
  const s = session({ alt: LOCAL });
  await call(s, "/api/admin/thing", "POST", {});
  assert.equal(sent.at(-1).url, `${LOCAL}/api/admin/thing`);
  assert.equal(sent.at(-1).method, "POST");
  assert.deepEqual([s.origin, s.alt], [LOCAL, HOME]);
  assert.equal(globalThis.phone.kept.origin, LOCAL);
});

test("a wrong certificate at Relay's address leads to the outside address, checked by the system", async () => {
  const sent = network({ [HOME]: "mismatch", [AWAY]: "ok" });
  const s = session({ remote: AWAY });
  await call(s, "/api/admin/thing");
  assert.equal(s.away, true);
  assert.equal(sent.at(-1).fingerprint, "system");
});

test("when only the .local name answers, with another certificate, the person is told it changed", async () => {
  network({ [LOCAL]: "mismatch" });
  const s = session({ alt: LOCAL });
  await assert.rejects(call(s, "/api/admin/thing"), { code: "ERR_CERT_CHANGED" });
  assert.equal(s.origin, HOME);
});

test("a change that may have arrived before the line dropped is not sent twice", async () => {
  const sent = network({ [LOCAL]: "ok" });
  await assert.rejects(call(session({ alt: LOCAL }), "/api/admin/thing", "POST", {}), { code: "ERR_NETWORK" });
  assert.deepEqual(sent.filter((r) => r.method === "POST"), []);
});

test("the key Relay gives is kept and pinned beside the certificate", async () => {
  network({ [HOME]: { url: "", key: KEY } });
  const s = session({});
  await learnOutside(s);
  assert.equal(globalThis.phone.kept.key, KEY);
  assert.equal(trustFor(s, `${HOME}/x`), `${CERT},${KEY}`);
});
