import RelayWatch from "../../modules/relay-watch";
import { useCrewStore } from "./crewStore";
import { useTalkStore } from "./talkStore";
import { useTallyStore } from "./tallyStore";

// What the watch app shows and what it may ask for. The watch holds no sign-in and no microphone: the phone does it all.

/** A held Talk button is repeated by the watch every second; silent this long, it is taken as let go. */
export const HELD_MS = 2500;
/** A live camera is told again this often; the watch stops believing it after 10 seconds. */
export const RENEW_MS = 4000;
/** As many pages as the watch is sent, and as much of each. */
const PAGES = 5;
const WORDS = 500;

export type WatchState = {
  v: 1;
  signedIn: boolean;
  pages: { token: string; message: string; sender: string; sent: number }[];
  camera: number | null;
  onAir: boolean;
  /** Tally has not been read lately, so "off" is not to be believed. */
  stale: boolean;
  talk: "off" | "connecting" | "online" | "retrying";
  talking: boolean;
  latched: boolean;
  at: number;
};

export function watchState(now: number): WatchState {
  const { session, notices, prefs } = useCrewStore.getState();
  const { cameras, mine, stale } = useTallyStore.getState();
  const { status, pressed, latched } = useTalkStore.getState();
  const signedIn = !!session;
  return {
    v: 1,
    signedIn,
    // Behind the app lock nothing is shown, here or on the wrist.
    pages: signedIn && prefs.pages && !prefs.lock
      ? notices.slice(0, PAGES).map((n) => ({ token: n.token, message: n.message.slice(0, WORDS), sender: n.sender ?? "", sent: n.sent_ts }))
      : [],
    camera: signedIn ? mine : null,
    onAir: signedIn && !stale && !!cameras.find((c) => c.n === mine)?.program,
    stale,
    talk: status,
    talking: pressed,
    latched,
    at: now,
  };
}

let heard = 0;
let holding = false;

/** `lost`: the watch went away without letting go, which is never a press meant to latch. */
function letGo(lost = false) {
  holding = false;
  const talk = useTalkStore.getState();
  if (lost) talk.release();
  else talk.button(false);
}

export function watchCommand(json: string, now: number) {
  let command: { type?: unknown; token?: unknown; down?: unknown };
  try {
    command = JSON.parse(json) ?? {};
  } catch {
    return;
  }
  if (command.type === "talk") {
    if (command.down === true) {
      heard = now;
      if (!holding && useCrewStore.getState().session) {
        holding = true;
        useTalkStore.getState().button(true);
      }
    } else if (holding) letGo();
  } else if (command.type === "confirm") {
    const { notices, gotIt } = useCrewStore.getState();
    if (notices.some((n) => n.token === command.token)) void gotIt(command.token as string);
  }
}

let told = "";
let toldAt = 0;
let wasOnAir = false;

/** Tells the watch when something changed, or a live camera is due to be told again. */
export function tellWatch(now: number, again = false) {
  if (holding && now - heard > HELD_MS) letGo(true);
  const state = watchState(now);
  const words = JSON.stringify({ ...state, at: 0 });
  if (!again && words === told && !(state.onAir && now - toldAt >= RENEW_MS)) return;
  told = words;
  toldAt = now;
  const urgent = state.onAir !== wasOnAir;
  wasOnAir = state.onAir;
  void RelayWatch?.send(JSON.stringify(state), urgent).catch(() => {});
}

/** Runs while the app does. */
export function startWatch(): () => void {
  if (!RelayWatch) return () => {};
  const listener = RelayWatch.addListener("onCommand", ({ json }) => {
    watchCommand(json, Date.now());
    tellWatch(Date.now(), json.includes('"sync"'));
  });
  const timer = setInterval(() => tellWatch(Date.now()), 500);
  return () => {
    listener.remove();
    clearInterval(timer);
    if (holding) letGo(true);
  };
}
