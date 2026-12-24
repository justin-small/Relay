import { mediaDevices, RTCPeerConnection, type MediaStream } from "@livekit/react-native-webrtc";
import * as SecureStore from "expo-secure-store";
import { userAgent } from "./agent";
import { keepItem, rekeep } from "./keychain";
import { openLink, type Link } from "./link";
import PinnedHttp from "../../modules/relay-pinned-http";
import { trustFor, type Session } from "./relay";

// The intercom from outside the building, as the remote phone page does it (app/modules/intercom_remote/static/
// phone.js): a socket to Relay through the tunnel, and one WebRTC connection to Cloudflare Realtime whose tracks Relay
// chooses: one per channel heard, or, once this phone has offered a microphone it talks with, one without its own voice.
// The microphone is open only while Relay holds a talk lease for this phone.

export type RemoteMessage = { type: string; [key: string]: unknown };

export type RemoteHandlers = {
  /** A message of Relay's that is not an answer to one of ours: welcome, config, talk results. */
  message: (m: RemoteMessage) => void;
  /** Whether Relay says this phone is talking: the microphone follows it. */
  talking: () => boolean;
  status: (status: "connecting" | "online" | "retrying", note: string | null) => void;
  /** Off the intercom for good, with why. */
  gone: (note: string) => void;
  /** The channels this phone listens to and may talk on; audio is connected again when either changes. */
  chosen: () => { listen: number[]; talk: number[] };
};

export type RemoteTalk = {
  send: (message: object) => void;
  /** Connects the audio again if the chosen channels changed. */
  follow: () => void;
  /** Opens or closes the microphone to match the talk lease. */
  paint: () => void;
  /** Whether the microphone is connected, so that asking to talk means being heard. */
  ready: () => boolean;
  /** Closes a line that has gone silent and opens it again. */
  drop: () => void;
  stop: () => void;
};

const CREDENTIAL = "relay.crew.intercom.outside.v1";
const BACKOFF_S = [1, 2, 5, 10, 30];
const STUN = [{ urls: "stun:stun.cloudflare.com:3478" }];
const ANSWER_MS = 30_000;

/** Held while the app runs, so a reconnect does not need the phone unlocked. */
let secretKept: string | null = null;

export function forgetRemoteTalk(): Promise<void> {
  secretKept = null;
  return SecureStore.deleteItemAsync(CREDENTIAL);
}

export function rekeepRemoteTalk(): Promise<void> {
  return rekeep(CREDENTIAL);
}

/** This phone's sign-in to the outside intercom, made once from the account's session. */
async function credential(session: Session, base: string): Promise<string> {
  const kept = secretKept ?? (await SecureStore.getItemAsync(CREDENTIAL));
  if (kept) return (secretKept = kept);
  const url = `${base}/intercom/remote/api/sign-in`;
  const answer = await PinnedHttp.request({
    url,
    method: "POST",
    fingerprint: trustFor(session, url),
    headers: { Cookie: session.cookie, "Content-Type": "application/json", "User-Agent": await userAgent() },
    body: JSON.stringify({ name: "Relay Crew app" }),
  });
  if (answer.status === 403) throw new Refused("Your account may not use the intercom from outside. Ask your Relay administrator.");
  if (answer.status !== 200) throw new Error("sign-in");
  const { credential: made } = JSON.parse(answer.body) as { credential: string };
  await keepItem(CREDENTIAL, made);
  return (secretKept = made);
}

class Refused extends Error {}

export function startRemoteTalk(session: Session, on: RemoteHandlers): RemoteTalk {
  const base = (session.remote ?? "").replace(/\/remote-app$/, "");
  let link: Link | null = null;
  let online = false;
  let stopped = false;
  let tries = 0;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let rebuild: ReturnType<typeof setTimeout> | undefined;
  let pc: RTCPeerConnection | null = null;
  let mic: MediaStream | null = null;
  let built = "";
  let building = false;
  let again = false;
  let failures = 0;
  const pending = new Map<string, { done: (m: RemoteMessage) => void; fail: (why: string) => void }>();

  function send(message: object) {
    if (online) link?.send(JSON.stringify(message));
  }

  /** One request, answered by the reply type Relay sends back. */
  function ask(message: object, reply: string): Promise<RemoteMessage> {
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => finish(() => reject(new Error("No answer from Relay"))), ANSWER_MS);
      const finish = (then: () => void) => {
        clearTimeout(timer);
        pending.delete(reply);
        then();
      };
      pending.set(reply, { done: (m) => finish(() => resolve(m)), fail: (why) => finish(() => reject(new Error(why))) });
      send(message);
    });
  }

  function paint() {
    const track = mic?.getAudioTracks()[0];
    if (track) track.enabled = on.talking();
  }

  function teardown() {
    mic?.getTracks().forEach((t) => t.stop());
    mic = null;
    pc?.close();
    pc = null;
  }

  async function audio() {
    teardown();
    const want = on.chosen();
    built = JSON.stringify(want);
    if (!want.listen.length && !want.talk.length) return;
    // The microphone prompt comes first: Cloudflare drops a session nothing connects to within a few seconds.
    if (want.talk.length) mic = await mediaDevices.getUserMedia({ audio: true });
    const opened = await ask({ type: "cf.open" }, "cf.session");
    if (!opened.sessionId) throw new Error("No session");
    // Relay hands over TURN as well as STUN when it can: some mobile networks block Cloudflare's direct UDP.
    const servers = Array.isArray(opened.iceServers) && opened.iceServers.length ? (opened.iceServers as typeof STUN) : STUN;
    const conn = new RTCPeerConnection({ bundlePolicy: "max-bundle", iceServers: servers });
    pc = conn;
    // The library's events are not in its types.
    const events = conn as unknown as { addEventListener: (type: string, listener: () => void) => void };
    events.addEventListener("connectionstatechange", () => {
      if (conn !== pc) return;
      if (conn.connectionState === "connected") send({ type: "cf.connected" });
      if (conn.connectionState === "failed") void build();
    });
    const track = mic?.getAudioTracks()[0];
    if (track) {
      track.enabled = false;
      const transceiver = conn.addTransceiver(track, { direction: "sendonly" });
      await conn.setLocalDescription(await conn.createOffer({}));
      const out = await ask(
        { type: "cf.push", mid: transceiver.mid, sessionDescription: { type: "offer", sdp: conn.localDescription?.sdp } },
        "cf.pushed",
      );
      await conn.setRemoteDescription(out.sessionDescription as { type: string; sdp: string });
      // Cloudflare refuses a pull into a session whose connection is not up yet.
      await connected(conn);
    }
    if (want.listen.length) {
      const out = await ask({ type: "cf.pull" }, "cf.pulled");
      if (out.sessionDescription) {
        await conn.setRemoteDescription(out.sessionDescription as { type: string; sdp: string });
        await conn.setLocalDescription(await conn.createAnswer());
        await ask(
          { type: "cf.renegotiate", sessionDescription: { type: "answer", sdp: conn.localDescription?.sdp } },
          "cf.renegotiated",
        );
      }
    }
    paint();
  }

  function connected(conn: RTCPeerConnection): Promise<void> {
    return new Promise((resolve, reject) => {
      const end = Date.now() + 15_000;
      const check = () => {
        if (conn.connectionState === "connected") return resolve();
        if (conn !== pc || Date.now() > end || conn.connectionState === "failed" || conn.connectionState === "closed") {
          return reject(new Error("Audio did not connect."));
        }
        setTimeout(check, 250);
      };
      check();
    });
  }

  /** One build at a time; a change asked for meanwhile is built next. */
  async function build() {
    clearTimeout(rebuild);
    if (building) {
      again = true;
      return;
    }
    building = true;
    do {
      again = false;
      try {
        await audio();
        failures = 0;
        on.status("online", null);
      } catch (error) {
        const why = error instanceof Error && error.message ? error.message : "Audio did not connect.";
        on.status("online", why);
        if (!again && online) rebuild = setTimeout(() => void build(), Math.min(30_000, 2000 * 2 ** failures++));
      }
    } while (again && online);
    building = false;
  }

  function follow() {
    if (online && JSON.stringify(on.chosen()) !== built) void build();
  }

  function onMessage(m: RemoteMessage) {
    const answered = pending.get(m.type);
    if (answered) return answered.done(m);
    if (m.type === "error" && String(m.for ?? "").startsWith("cf.")) {
      return pending.forEach((waiting) => waiting.fail(String(m.text ?? "Failed")));
    }
    if (m.type === "welcome") {
      tries = 0;
      online = true;
      if (typeof m.credential === "string") void keepItem(CREDENTIAL, (secretKept = m.credential));
      on.message(m);
      built = "";
      void build();
      return;
    }
    if (m.type === "link") return on.status("online", String(m.text ?? ""));
    on.message(m);
  }

  function offline() {
    online = false;
    clearTimeout(rebuild);
    pending.forEach((waiting) => waiting.fail("Disconnected."));
    teardown();
  }

  async function connect() {
    let secret: string;
    try {
      secret = await credential(session, base);
    } catch (error) {
      if (stopped) return;
      if (error instanceof Refused) return on.gone(error.message);
      return later("The outside intercom could not be reached.");
    }
    if (stopped) return;
    const opened = openLink(session, `${base}/intercom/remote/ws`, true, (event) => {
      if (link !== opened) return;
      if (event.type === "open") return opened.send(JSON.stringify({ type: "hello", credential: secret }));
      if (event.type === "text") {
        try {
          onMessage(JSON.parse(event.data ?? "") as RemoteMessage);
        } catch {
          // Not one of ours.
        }
        return;
      }
      if (event.type !== "close") return;
      link = null;
      offline();
      if (event.code === 4409) return on.gone("The intercom is open for this phone somewhere else.");
      if (event.code === 4401 || event.code === 4403) void forgetRemoteTalk();
      if (event.code === 4403) return on.gone("This phone was signed out of the intercom.");
      later(event.code === 4503 ? "Lost the link to the church." : null);
    });
    link = opened;
  }

  function later(note: string | null) {
    on.status("retrying", note);
    retry = setTimeout(() => void connect(), 1000 * (BACKOFF_S[Math.min(tries++, BACKOFF_S.length - 1)] ?? 30));
  }

  on.status("connecting", null);
  void connect();

  return {
    send,
    follow,
    paint,
    ready: () => !!mic?.getAudioTracks()[0] && pc?.connectionState === "connected",
    drop: () => {
      const dead = link;
      link = null;
      dead?.close();
      offline();
      later("Lost the link to the church.");
    },
    stop: () => {
      stopped = true;
      clearTimeout(retry);
      offline();
      link?.close();
      link = null;
    },
  };
}
