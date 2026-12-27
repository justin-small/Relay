// The phone app's stores (apps/mobile/src/state), run as written. Stood in for: the phone itself (keychain, database,
// notifications, microphone, native connections) and Relay's answers; zustand is replaced by the few lines of it used.
import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { existsSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const phone = (globalThis.phone = { alerts: [], watch: [], sent: [], answers: {}, sockets: [], talk: [] });

const stubs = {
  zustand: `export const create = (make) => {
    let state;
    const set = (patch) => { state = { ...state, ...(typeof patch === "function" ? patch(state) : patch) }; };
    const get = () => state;
    state = make(set, get);
    const use = (pick = (s) => s) => pick(state);
    use.getState = get; use.setState = set;
    return use;
  };`,
  "react-native": `export const Vibration = { vibrate() {} }; export const Platform = { get OS() { return globalThis.phone.os ?? "ios"; } };
    export const PermissionsAndroid = { async request() { return globalThis.phone.micRefused ? "denied" : "granted"; } }; export const AppState = { currentState: "active" };`,
  "expo-secure-store": `export async function getItemAsync() { return null; } export async function deleteItemAsync() {}`,
  "@livekit/react-native": `export const AudioSession = { async startAudioSession() {}, async stopAudioSession() {} };`,
  "livekit-client": `export const RoomEvent = { TrackSubscribed: 1, Disconnected: 2 }; export const Track = { Source: {} };
    export async function createLocalAudioTrack() { if (globalThis.phone.micRefused) throw new Error("refused"); return { mediaStreamTrack: {}, stop() {} }; }
    export class Room {
      remoteParticipants = new Map();
      localParticipant = { async publishTrack() { if (globalThis.phone.publishFails) throw new Error("not armed"); }, async unpublishTrack() {} };
      on() {} async connect() {} async disconnect() {}
    }`,
  "data/alerts": `export async function startAlerts() { globalThis.phone.alerts.push("start"); return true; }
    export async function stopAlerts() { globalThis.phone.alerts.push("stop"); }
    export async function planCallReminders() {}`,
  "data/localDatabase": `export async function forgetAll() {} export async function recall() { return {}; } export async function remember() {}`,
  "data/prefs": `export const defaults = { reminders: false, pages: true };
    export async function loadPrefs() { return { ...defaults, ...globalThis.phone.prefs }; }
    export async function savePrefs() {} export async function rekeepPrefs() {}`,
  "data/relay": `export class RelayError extends Error { constructor(status, message) { super(message); this.status = status; } }
    export const explain = (e) => e.message;
    export async function call(_session, path, method = "GET", body) {
      globalThis.phone.sent.push({ path, method, body });
      const answer = globalThis.phone.answers[path];
      if (answer) return answer(body);
      return { notifications: [], channels: [], messages: [] };
    }
    export async function loadSession() { return null; }
    export async function signIn() { return { session: { origin: "https://relay.test" }, me: { id: 1 } }; }
    export async function signOut() {} export async function forgetSession() {} export async function rekeepSession() {}
    export async function learnOutside() {} export async function startDemo() {} export async function whoAmI() {}`,
  "data/keychain": `export async function keepItem() {} export async function rekeep() {}`,
  "data/link": `export function pinSockets() {}
    export function openLink(_s, _u, _socket, on) {
      const link = { on, sent: [], closed: false, send(d) { link.sent.push(JSON.parse(d)); }, close() { link.closed = true; } };
      globalThis.phone.sockets.push(link);
      return link;
    }`,
  "data/remoteTalk": `export function startRemoteTalk() {} export async function forgetRemoteTalk() {} export async function rekeepRemoteTalk() {}`,
  "data/talkKeeper": `export const TAP_MS = 350; export async function keepTalking() { globalThis.phone.kept = (globalThis.phone.kept ?? 0) + 1; } export async function stopKeeping() {}`,
  "hooks": `export function clearDrafts() {}`,
  "modules/relay-watch": `export default { async send(json, urgent) { globalThis.phone.watch.push({ ...JSON.parse(json), urgent }); },
    addListener() { return { remove() {} }; } };`,
  "data/onAir": `export async function showOnAir() {} export async function endOnAir() {}`,
};

registerHooks({
  resolve(specifier, context, next) {
    const local = specifier.replace(/^(\.\.?\/)+/, "");
    const name = specifier in stubs ? specifier : specifier.startsWith(".") && context.parentURL?.includes("/apps/mobile/")
      ? local in stubs ? local : `data/${local}` in stubs && context.parentURL.includes("/data/") ? `data/${local}` : null : null;
    if (name) return { url: `stub:${name}`, shortCircuit: true };
    if (specifier.startsWith(".") && context.parentURL?.includes("/apps/mobile/")) {
      const ts = new URL(`${specifier}.ts`, context.parentURL);
      if (existsSync(fileURLToPath(ts))) return { url: ts.href, shortCircuit: true };
    }
    return next(specifier, context);
  },
  load(url, context, next) {
    return url.startsWith("stub:") ? { format: "module", source: stubs[url.slice(5)], shortCircuit: true } : next(url, context);
  },
});

const { useCrewStore } = await import("../../apps/mobile/src/state/crewStore.ts");
const { useTalkStore } = await import("../../apps/mobile/src/state/talkStore.ts");
const { useTallyStore } = await import("../../apps/mobile/src/state/tallyStore.ts");
const { HELD_MS, RENEW_MS, tellWatch, watchCommand, watchState } = await import("../../apps/mobile/src/state/watchLink.ts");
const { RelayError } = await import("stub:data/relay");

const SESSION = { origin: "https://relay.test" };
const settle = () => new Promise((done) => setImmediate(done));

test("signing in again starts the background checks when the switch is still on (MOB-06)", async () => {
  useCrewStore.setState({ prefs: { reminders: true, pages: true } });
  phone.alerts.length = 0;
  await useCrewStore.getState().signIn({}, "a", "b");
  assert.deepEqual(phone.alerts, ["start"]);
});

test("an offline message is dropped only when Relay refuses the message itself (MOB-05)", async () => {
  for (const [status, kept] of [[400, false], [403, false], [404, true], [500, true], [503, true]]) {
    phone.answers = { "/crew/api/chat/send": () => { throw new RelayError(status, "no"); } };
    useCrewStore.setState({ session: SESSION, queued: [{ key: "k", channel: "team", body: "hi", ts: 1 }], refused: null });
    await useCrewStore.getState().refreshChat();
    assert.equal(useCrewStore.getState().queued.length, kept ? 1 : 0, `status ${status}`);
    assert.equal(!!useCrewStore.getState().refused, !kept, `status ${status}`);
  }
  assert.equal(phone.sent.findLast((s) => s.path === "/crew/api/chat/send").body.key, "k");
  phone.answers = {};
});

test("a notification put aside stays away (MOB-02)", async () => {
  phone.answers = { "/crew/api/notifications": () => ({ notifications: [{ token: "t" }] }) };
  useCrewStore.setState({ session: SESSION });
  await useCrewStore.getState().refreshNotices();
  useCrewStore.getState().putAside("t");
  await useCrewStore.getState().refreshNotices();
  assert.deepEqual(useCrewStore.getState().notices, []);
  phone.answers = {};
});

/** Joined, welcomed, with one Talk channel; `room` says whether its audio has connected. */
async function joined(room) {
  useTalkStore.getState().leave();
  phone.sockets.length = 0;
  phone.answers = { "/intercom/api/phones": () => ({ credential: "c" }) };
  await useTalkStore.getState().join(SESSION);
  const socket = phone.sockets[0];
  const say = (m) => socket.on({ type: "text", data: JSON.stringify(m) });
  say({ type: "welcome", channels: [{ id: 7, name: "Cameras", can_talk: 1, talk_selected: 1, can_listen: 1, listen_selected: 1, volume: 100 }] });
  if (room) say({ type: "token", channel: 7, token: "t" });
  await settle();
  return { socket, say };
}
const requests = (socket) => socket.sent.filter((m) => m.type === "talk.request");

test("talk is asked for only once the microphone is in the channel (MOB-09)", async () => {
  for (const [room, fails] of [[false, false], [true, true]]) {
    phone.publishFails = fails;
    const { socket } = await joined(room);
    await useTalkStore.getState().press(false);
    assert.deepEqual(requests(socket), [], `room ${room}, publish fails ${fails}`);
    assert.equal(useTalkStore.getState().results[7].reason, "connecting");
    assert.equal(useTalkStore.getState().pressed, false);
  }
  phone.publishFails = false;
  const { socket } = await joined(true);
  await useTalkStore.getState().press(false);
  assert.deepEqual(requests(socket)[0].channels, [7]);
  useTalkStore.getState().leave();
});

test("on Android a microphone allowed after joining still keeps the intercom going with the screen off", async () => {
  Object.assign(phone, { os: "android", micRefused: true, kept: 0 });
  const { socket } = await joined(true);
  assert.equal(phone.kept, 0);
  phone.micRefused = false;
  for (let i = 0; i < 2; i++) {
    await useTalkStore.getState().press(false);
    useTalkStore.getState().release();
    await settle();
  }
  assert.equal(requests(socket).length, 2);
  assert.equal(phone.kept, 1, "started once");
  useTalkStore.getState().leave();
  phone.os = undefined;
});

test("a latch Relay ended is let go, whatever the reason (MOB-10)", async () => {
  const ends = [{ type: "talk.denied", reason: "busy" }, { type: "talk.preempted" }, ...["expired", "latch_limit", "muted", "rights", "released_by_operator"].map((reason) => ({ type: "talk.released", reason }))];
  for (const end of ends) {
    const { say } = await joined(true);
    await useTalkStore.getState().press(true);
    say({ ...end, channel: 7 });
    assert.equal(useTalkStore.getState().latched, false, end.reason ?? end.type);
    assert.equal(useTalkStore.getState().pressed, false, end.reason ?? end.type);
  }
  useTalkStore.getState().leave();
});

test("a latch about to end is said (MOB-11)", async () => {
  const { say } = await joined(true);
  say({ type: "talk.warning", channel: 7, seconds_left: 10 });
  assert.equal(useTalkStore.getState().warning, "Latch ends in 10 s on Cameras.");
  useTalkStore.getState().leave();
});

test("a line that goes silent is closed and tried again (MOB-08)", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval", "setTimeout", "Date"], now: 1_000_000 });
  const { socket } = await joined(false);
  for (let i = 0; i < 3; i++) t.mock.timers.tick(25_000);
  assert.equal(socket.closed, true);
  assert.equal(useTalkStore.getState().status, "retrying");
  useTalkStore.getState().leave();
});

const command = (body, now) => watchCommand(JSON.stringify(body), now);

test("a Talk button held on the watch is let go when the watch goes silent", async () => {
  const { socket } = await joined(true);
  useCrewStore.setState({ session: SESSION });
  command({ type: "talk", down: true }, 1000);
  await settle();
  assert.equal(requests(socket).length, 1);
  tellWatch(1000 + HELD_MS);
  assert.equal(useTalkStore.getState().pressed, true);
  tellWatch(1001 + HELD_MS);
  assert.equal(useTalkStore.getState().pressed, false);
  assert.ok(socket.sent.some((m) => m.type === "talk.release"));
  useTalkStore.getState().leave();
});

test("the watch confirms only a page it was sent, and sees none behind the app lock", async () => {
  useCrewStore.setState({ session: SESSION, prefs: { pages: true }, notices: [{ token: "t", message: "Come", sender: null, sent_ts: 1 }] });
  assert.equal(watchState(0).pages[0].token, "t");
  useCrewStore.setState({ prefs: { pages: true, lock: true } });
  assert.deepEqual(watchState(0).pages, []);
  phone.sent.length = 0;
  command({ type: "confirm", token: "other" }, 0);
  watchCommand("not json", 0);
  await settle();
  assert.deepEqual(phone.sent, []);
  command({ type: "confirm", token: "t" }, 0);
  await settle();
  assert.equal(phone.sent[0].path, "/crew/notification/t");
});

test("the watch is told again while its camera is live", () => {
  useCrewStore.setState({ session: SESSION });
  useTallyStore.setState({ cameras: [{ n: 2, program: true }], mine: 2, stale: false });
  phone.watch.length = 0;
  tellWatch(10_000);
  tellWatch(10_500);
  tellWatch(10_000 + RENEW_MS);
  assert.deepEqual(phone.watch.map((s) => [s.onAir, s.urgent]), [[true, true], [true, false]]);
  useTallyStore.setState({ stale: true });
  tellWatch(20_000);
  assert.equal(phone.watch.at(-1).onAir, false);
});
