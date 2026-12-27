import { AudioSession } from "@livekit/react-native";
import * as SecureStore from "expo-secure-store";
import { createLocalAudioTrack, Room, RoomEvent, Track, type LocalAudioTrack } from "livekit-client";
import { PermissionsAndroid, Platform, Vibration } from "react-native";
import { create } from "zustand";
import { keepItem, rekeep } from "../data/keychain";
import { openLink, pinSockets, type Link } from "../data/link";
import { forgetRemoteTalk, rekeepRemoteTalk, startRemoteTalk, type RemoteTalk } from "../data/remoteTalk";
import { loadPrefs } from "../data/prefs";
import { call, explain, type Session } from "../data/relay";
import { keepTalking, stopKeeping, TAP_MS } from "../data/talkKeeper";

// The phone's side of the intercom, as the crew web page does it (app/modules/intercom/static/crew.js): one
// socket to Relay for channels and talk leases, and one LiveKit room for each channel in use. The microphone is
// published to each room with Talk selected and stays off until Relay grants a lease.

export type IntercomChannel = {
  id: number;
  name: string;
  can_talk: number;
  can_listen: number;
  talk_selected: number;
  listen_selected: number;
  volume: number;
};

export type TalkResult = { state: "talking" | "waiting" | "denied" | "cut" | "ended"; position?: number; reason?: string; by?: string };

type Activity = { talkers?: { name: string }[]; listening?: number };

type TalkState = {
  status: "off" | "connecting" | "online" | "retrying";
  channels: IntercomChannel[];
  activity: Record<number, Activity>;
  results: Record<number, TalkResult>;
  pressed: boolean;
  latched: boolean;
  /** On the intercom from outside the building, where volume is the device's own. */
  outside: boolean;
  /** Why something did not work, or why this phone is off the intercom. */
  note: string | null;
  /** A latch about to end. */
  warning: string | null;
  join: (session: Session) => Promise<void>;
  leave: () => void;
  choose: (id: number, patch: Partial<Pick<IntercomChannel, "talk_selected" | "listen_selected" | "volume">>) => void;
  press: (latched: boolean) => Promise<void>;
  release: () => void;
  /** A headset, push-to-talk or watch button: hold to talk, short press to latch. */
  button: (down: boolean) => void;
  /** Forgets this phone's intercom sign-in, with the account. */
  forget: () => Promise<void>;
  /** Saves the sign-ins again so a locked phone can read them. */
  rekeep: () => Promise<void>;
};

const CREDENTIAL = "relay.crew.intercom.v1";
const BACKOFF_S = [1, 2, 5, 10, 30];
const JOIN_S = [2, 4, 8, 16, 30];

type Slot = {
  room: Room | null;
  joining: boolean;
  track: LocalAudioTrack | null;
  /** The microphone being put into the room. */
  mic?: Promise<boolean>;
  published?: boolean;
  wait?: ReturnType<typeof setTimeout>;
};

const rooms = new Map<number, Slot>();
let session: Session | null = null;
let link: Link | null = null;
/** Set while the intercom goes through Relay's outside address instead of the LiveKit rooms here. */
let remote: RemoteTalk | null = null;
let retry: ReturnType<typeof setTimeout> | undefined;
let beat: ReturnType<typeof setInterval> | undefined;
let pinger: ReturnType<typeof setInterval> | undefined;
let joinRetry: ReturnType<typeof setTimeout> | undefined;
let tries = 0;
let joinTries = 0;
let seq = 0;
/** The intercom sign-in, held while joined: a reconnect does not need the phone unlocked. */
let secretKept: string | null = null;
/** The channels of the last talk request. */
let asked: number[] = [];
/** Android's service that keeps the intercom going is running. */
let keeping = false;
let statser:ReturnType<typeof setInterval> | undefined;
let heard = 0;
let pingAt = 0;
let rtt: number | null = null;
/** Relay answers a ping every 25 s, so this long with nothing means the line is dead. */
const SILENT_MS = 60_000;

const DEMO: IntercomChannel[] = [
  { id: 1, name: "Production", can_talk: 1, can_listen: 1, talk_selected: 1, listen_selected: 1, volume: 100 },
  { id: 2, name: "Cameras", can_talk: 1, can_listen: 1, talk_selected: 0, listen_selected: 1, volume: 70 },
  { id: 3, name: "Director", can_talk: 0, can_listen: 1, talk_selected: 0, listen_selected: 0, volume: 100 },
];

const wanted = (c: IntercomChannel) => !!((c.can_listen && c.listen_selected) || (c.can_talk && c.talk_selected));
const targets = (channels: IntercomChannel[]) => channels.filter((c) => c.can_talk && c.talk_selected).map((c) => c.id);
const busy = (results: Record<number, TalkResult>) =>
  Object.values(results).some((r) => r.state === "talking" || r.state === "waiting");

export const useTalkStore = create<TalkState>((set, get) => {
  function send(message: object) {
    if (remote) return remote.send(message);
    if (get().status === "online") link?.send(JSON.stringify(message));
  }

  function goOutside(current: Session) {
    link?.close();
    link = null;
    clearInterval(pinger);
    for (const id of [...rooms.keys()]) leaveRoom(id);
    pinSockets(null);
    set({ outside: true });
    const ids = (may: "can_listen" | "can_talk", picked: "listen_selected" | "talk_selected") =>
      get()
        .channels.filter((c) => c[may] && c[picked])
        .map((c) => c.id);
    remote = startRemoteTalk(current, {
      message: (m) => onMessage(m as unknown as Parameters<typeof onMessage>[0]),
      talking: () => get().pressed && Object.values(get().results).some((r) => r.state === "talking"),
      chosen: () => ({ listen: ids("can_listen", "listen_selected"), talk: ids("can_talk", "talk_selected") }),
      status: (status, note) => {
        if (status !== "online") offline();
        set({ status, note });
      },
      gone: (note) => stop(note),
    });
  }

  function setTrack(id: number, on: boolean) {
    const track = rooms.get(id)?.track;
    if (track) track.mediaStreamTrack.enabled = on;
  }

  function muteAll() {
    rooms.forEach((_slot, id) => setTrack(id, false));
  }

  function volumes(id: number, room: Room) {
    const channel = get().channels.find((c) => c.id === id);
    const volume = channel?.listen_selected ? Math.max(0, Math.min(1, channel.volume / 100)) : 0;
    room.remoteParticipants.forEach((p) =>
      p.audioTrackPublications.forEach((pub) => {
        // react-native-webrtc's own control for how loud a remote track plays.
        (pub.track?.mediaStreamTrack as { _setVolume?: (v: number) => void } | undefined)?._setVolume?.(volume);
      }),
    );
  }

  function leaveRoom(id: number) {
    const slot = rooms.get(id);
    rooms.delete(id);
    if (!slot) return;
    clearTimeout(slot.wait);
    slot.track?.stop();
    void slot.room?.disconnect().catch(() => {});
  }

  function retryJoins() {
    if (joinRetry || get().status !== "online") return;
    joinRetry = setTimeout(
      () => {
        joinRetry = undefined;
        if (get().status === "online") syncRooms();
      },
      1000 * (JOIN_S[Math.min(joinTries++, JOIN_S.length - 1)] ?? 30),
    );
  }

  function failJoin(id: number, slot: Slot | undefined) {
    if (!slot || rooms.get(id) !== slot || slot.room) return;
    clearTimeout(slot.wait);
    rooms.delete(id);
    retryJoins();
  }

  function joinRoom(id: number) {
    const slot: Slot = { room: null, joining: true, track: null };
    rooms.set(id, slot);
    slot.wait = setTimeout(() => failJoin(id, slot), 10_000);
    send({ type: "token", channel: id });
  }

  async function connectRoom(id: number, token: string) {
    const slot = rooms.get(id);
    if (!slot || slot.room || !session) return;
    clearTimeout(slot.wait);
    // Relay's proxy serves `/intercom/rtc`, the single-connection `/rtc/v1` it does not.
    const room = new Room({ adaptiveStream: false, dynacast: false, singlePeerConnection: false });
    slot.room = room;
    room.on(RoomEvent.TrackSubscribed, () => volumes(id, room));
    room.on(RoomEvent.Disconnected, () => {
      if (rooms.get(id) !== slot) return;
      rooms.delete(id);
      slot.track?.stop();
      retryJoins();
    });
    try {
      await room.connect(`${session.origin.replace(/^https:/, "wss:")}/intercom`, token, { autoSubscribe: true });
      if (rooms.get(id) !== slot) return void room.disconnect();
      slot.joining = false;
      joinTries = 0;
      volumes(id, room);
      await publish(id);
    } catch {
      if (rooms.get(id) === slot) rooms.delete(id);
      retryJoins();
    }
  }

  /** Puts the microphone, switched off, into a channel with Talk selected. True once it is there. */
  function publish(id: number): Promise<boolean> {
    const slot = rooms.get(id);
    const channel = get().channels.find((c) => c.id === id);
    if (!slot?.room || slot.joining || !channel?.can_talk || !channel.talk_selected) return Promise.resolve(false);
    if (slot.published) return Promise.resolve(true);
    slot.mic ??= addMic(id, slot, slot.room).finally(() => {
      slot.mic = undefined;
    });
    return slot.mic;
  }

  async function addMic(id: number, slot: Slot, room: Room): Promise<boolean> {
    let track: LocalAudioTrack;
    try {
      track = await createLocalAudioTrack({ echoCancellation: true, noiseSuppression: true, autoGainControl: true });
    } catch {
      set({ note: "The microphone is blocked. Allow it for Relay Crew in this device's settings." });
      return false;
    }
    if (rooms.get(id) !== slot) {
      track.stop();
      return false;
    }
    micWorks();
    track.mediaStreamTrack.enabled = false;
    slot.track = track;
    try {
      await room.localParticipant.publishTrack(track, { dtx: true, red: false, source: Track.Source.Microphone, name: "mic", audioPreset: { maxBitrate: 24_000 } });
      track.mediaStreamTrack.enabled = get().results[id]?.state === "talking";
      slot.published = slot.track === track;
      return slot.published;
    } catch {
      // Relay has not armed this channel yet: the next press tries again.
      track.stop();
      slot.track = null;
      return false;
    }
  }

  /** What the operator's live page shows for this phone, as the web page sends it. */
  async function stats() {
    let lost = 0;
    let received = 0;
    let jitter = 0;
    let tracks = 0;
    for (const slot of rooms.values()) {
      for (const p of slot.room?.remoteParticipants.values() ?? []) {
        for (const pub of p.audioTrackPublications.values()) {
          const read = pub.track as { getReceiverStats?: () => Promise<{ packetsLost?: number; packetsReceived?: number; jitter?: number } | undefined> } | undefined;
          const s = await read?.getReceiverStats?.().catch(() => undefined);
          if (!s) continue;
          lost += s.packetsLost ?? 0;
          received += s.packetsReceived ?? 0;
          jitter = Math.max(jitter, Math.round((s.jitter ?? 0) * 1000));
          tracks++;
        }
      }
    }
    send({ type: "stats", packets_lost: lost, packets_received: received, jitter_ms: jitter, rtt_ms: rtt, tracks });
  }

  /** Pings; a line that has said nothing for a while is closed and opened again. */
  function ping() {
    if (Date.now() - heard > SILENT_MS) {
      if (remote) return remote.drop();
      const dead = link;
      link = null;
      dead?.close();
      offline();
      return later();
    }
    pingAt = Date.now();
    send({ type: "ping" });
  }

  function syncRooms() {
    if (remote) return remote.follow();
    const want = get().channels.filter(wanted).map((c) => c.id);
    for (const id of want) {
      if (!rooms.has(id)) joinRoom(id);
      else {
        const room = rooms.get(id)?.room;
        if (room) volumes(id, room);
        void publish(id);
      }
    }
    for (const id of [...rooms.keys()]) if (!want.includes(id)) leaveRoom(id);
  }

  function release() {
    if (!get().pressed) return;
    send({ type: "talk.release" });
    muteAll();
    clearInterval(beat);
    set({ pressed: false, latched: false, warning: null });
    remote?.paint();
    setTimeout(() => {
      if (!get().pressed) set({ results: {} });
    }, 1500);
  }

  let buttonAt = 0;
  /** A headset, push-to-talk or watch button: hold to talk, or a short press to latch and another to stop. */
  function button(down: boolean) {
    if (down) {
      buttonAt = Date.now();
      if (!get().pressed) void get().press(false);
      return;
    }
    if (!get().pressed) return;
    const tap = !get().latched && Date.now() - buttonAt < TAP_MS;
    release();
    if (tap) void get().press(true);
  }

  /** Android: a foreground service, so Talk goes on with the screen locked. It may only hold a permitted microphone. */
  async function keepAlive() {
    if (Platform.OS !== "android") return;
    if ((await PermissionsAndroid.request("android.permission.RECORD_AUDIO")) !== "granted") return;
    const { buttons } = await loadPrefs();
    if (!session) return;
    await keepTalking(buttons, button);
    keeping = true;
  }

  /** The microphone works now. If it was refused on joining, the service could not start then. */
  function micWorks() {
    if (!keeping) void keepAlive().catch(() => {});
  }

  function offline() {
    clearInterval(beat);
    clearInterval(pinger);
    clearInterval(statser);
    muteAll();
    // A token asked for on this socket will never come.
    rooms.forEach((slot, id) => {
      if (!slot.room) leaveRoom(id);
    });
    set({ pressed: false, latched: false, results: {}, warning: null });
  }

  function onTalk(m: { type: string; channel: number; position?: number; reason?: string; by?: string }) {
    const state = ({ "talk.granted": "talking", "talk.queued": "waiting", "talk.denied": "denied", "talk.preempted": "cut", "talk.released": "ended" } as const)[
      m.type as "talk.granted"
    ];
    if (!state) return;
    const results = { ...get().results, [m.channel]: { state, position: m.position, reason: m.reason, by: m.by } };
    set({ results });
    setTrack(m.channel, state === "talking");
    remote?.paint();
    // A latch with every channel refused or ended: nothing is waiting, and Relay grants nothing without a new request.
    if (get().latched && !busy(results) && asked.every((id) => results[id])) set({ latched: false, pressed: false });
    if (!busy(results)) set({ warning: null });
    if (!busy(results) && !get().pressed) clearInterval(beat);
  }

  function onMessage(m: Record<string, never> & { type: string }) {
    const data = m as unknown as {
      type: string;
      channel: number;
      channels?: IntercomChannel[];
      activity?: Record<number, Activity>;
      credential?: string;
      token?: string;
      for?: string;
      text?: string;
      seconds_left?: number;
    };
    heard = Date.now();
    switch (data.type) {
      case "welcome":
        tries = 0;
        if (data.credential) {
          secretKept = data.credential;
          void keepItem(CREDENTIAL, data.credential);
        }
        set({ status: "online", channels: data.channels ?? [], activity: data.activity ?? {}, note: null });
        clearInterval(pinger);
        // Relay drops a socket that says nothing, inside or out.
        pinger = setInterval(ping, 25_000);
        clearInterval(statser);
        // The outside engine connects its own audio after this.
        if (remote) break;
        statser = setInterval(() => void stats(), 5000);
        syncRooms();
        break;
      case "pong":
        rtt = Date.now() - pingAt;
        break;
      case "talk.warning": {
        const name = get().channels.find((c) => c.id === data.channel)?.name;
        set({ warning: `Latch ends in ${data.seconds_left} s${name ? ` on ${name}` : ""}.` });
        Vibration.vibrate(300);
        break;
      }
      case "config":
        set({ channels: data.channels ?? [] });
        syncRooms();
        break;
      case "activity":
        set({ activity: { ...get().activity, [data.channel]: data as unknown as Activity } });
        break;
      case "token":
        if (data.token) void connectRoom(data.channel, data.token);
        break;
      case "error":
        if (data.for === "talk") set({ note: data.text ?? null });
        if (data.for === "token") failJoin(data.channel, rooms.get(data.channel));
        break;
      default:
        onTalk(m as unknown as Parameters<typeof onTalk>[0]);
    }
  }

  /** This phone's own intercom sign-in, made once from the account's session. */
  async function credential(current: Session): Promise<string> {
    const kept = secretKept ?? (await SecureStore.getItemAsync(CREDENTIAL));
    if (kept) return (secretKept = kept);
    const made = await call<{ credential: string }>(current, "/intercom/api/phones", "POST", { platform: Platform.OS === "ios" ? "ios" : "android" });
    await keepItem(CREDENTIAL, made.credential);
    return (secretKept = made.credential);
  }

  function dropCredential(): Promise<void> {
    secretKept = null;
    return SecureStore.deleteItemAsync(CREDENTIAL).catch(() => {});
  }

  async function connect() {
    const current = session;
    if (!current) return;
    clearTimeout(retry);
    // Asking anything finds where Relay is now.
    await call(current, "/api/admin/me").catch(() => {});
    if (session !== current) return;
    if (current.away && current.remote) return goOutside(current);
    let secret: string;
    try {
      secret = await credential(current);
    } catch (error) {
      set({ note: explain(error) });
      return later();
    }
    if (session !== current) return;
    const opened = openLink(current, `${current.origin}/intercom/ws`, true, (event) => {
      if (link !== opened) return;
      if (event.type === "open") return opened.send(JSON.stringify({ type: "hello", credential: secret }));
      if (event.type === "text") {
        try {
          onMessage(JSON.parse(event.data ?? "") as Parameters<typeof onMessage>[0]);
        } catch {
          // Not one of ours.
        }
        return;
      }
      if (event.type !== "close") return;
      link = null;
      offline();
      if (event.code === 4409) return stop("The intercom is open for this phone somewhere else.");
      if (event.code === 4403) {
        void dropCredential();
        return stop("This phone was signed out of the intercom.");
      }
      // Expired, or from another sign-in: make a new one.
      if (event.code === 4401) void dropCredential();
      later();
    });
    link = opened;
    heard = Date.now();
  }

  function later() {
    if (!session) return;
    set({ status: "retrying" });
    retry = setTimeout(() => void connect(), 1000 * (BACKOFF_S[Math.min(tries++, BACKOFF_S.length - 1)] ?? 30));
  }

  function stop(note: string | null) {
    session = null;
    clearTimeout(retry);
    clearTimeout(joinRetry);
    joinRetry = undefined;
    offline();
    for (const id of [...rooms.keys()]) leaveRoom(id);
    link?.close();
    link = null;
    remote?.stop();
    remote = null;
    secretKept = null;
    pinSockets(null);
    keeping = false;
    void stopKeeping().catch(() => {});
    void AudioSession.stopAudioSession().catch(() => {});
    set({ status: "off", channels: [], activity: {}, outside: false, note });
  }

  return {
    status: "off",
    channels: [],
    activity: {},
    results: {},
    pressed: false,
    latched: false,
    outside: false,
    note: null,
    warning: null,

    join: async (next) => {
      if (get().status !== "off") return;
      if (next.demo) return set({ status: "online", channels: DEMO, activity: { 2: { talkers: [{ name: "Jordan Lee" }] } }, note: null });
      session = next;
      set({ status: "connecting", note: null });
      pinSockets(next);
      await AudioSession.startAudioSession().catch(() => {});
      await keepAlive().catch(() => {});
      await connect();
    },

    leave: () => stop(null),

    choose: (id, patch) => {
      const channels = get().channels.map((c) => (c.id === id ? { ...c, ...patch } : c));
      set({ channels });
      const c = channels.find((x) => x.id === id);
      if (!c || !session) return;
      send({ type: "choice", channel: id, talk_selected: !!c.talk_selected, listen_selected: !!c.listen_selected, volume: c.volume });
      if (!c.talk_selected) {
        const slot = rooms.get(id);
        if (slot?.track) {
          void slot.room?.localParticipant.unpublishTrack(slot.track).catch(() => {});
          slot.track.stop();
          slot.track = null;
          slot.published = false;
        }
      }
      syncRooms();
    },

    press: async (latched) => {
      const { status, pressed, channels } = get();
      const to = targets(channels);
      if (status !== "online" || pressed || !to.length) return;
      set({ pressed: true, latched, results: {}, note: null });
      if (!session) {
        // The demo has nobody to hear it.
        return set({ results: Object.fromEntries(to.map((id) => [id, { state: "talking" }])) });
      }
      // Ask only for channels the microphone is in: Relay would grant the others, and nobody would hear.
      const ready = remote ? to.map(() => remote?.ready() ?? false) : await Promise.all(to.map(publish));
      if (!get().pressed) return; // let go while the microphone was starting
      if (remote?.ready()) micWorks();
      asked = to.filter((_, i) => ready[i]);
      const connecting = to.filter((_, i) => !ready[i]);
      set({ results: Object.fromEntries(connecting.map((id) => [id, { state: "denied", reason: "connecting" }])) });
      if (!asked.length) return set({ pressed: false, latched: false });
      send({ type: "talk.request", channels: asked, seq: ++seq, latched });
      clearInterval(beat);
      // The outside socket drops a talk lease sooner, as the remote phone page expects.
      beat = setInterval(() => send({ type: "talk.beat" }), remote ? 1000 : 2000);
    },

    release,
    button,

    forget: async () => {
      stop(null);
      await dropCredential();
      await forgetRemoteTalk().catch(() => {});
    },

    rekeep: async () => {
      await Promise.all([rekeep(CREDENTIAL), rekeepRemoteTalk()]);
    },
  };
});
