import * as SecureStore from "expo-secure-store";
import { AppState, Vibration } from "react-native";
import { create } from "zustand";
import { endOnAir, showOnAir } from "../data/onAir";
import { useCrewStore } from "./crewStore";
import { useTalkStore } from "./talkStore";

const KEY = "relay.crew.camera.v1";
/** With no answer for this long the lamp is not to be believed: a camera that reads "Off" may be on air. */
export const STALE_MS = 3000;

export type Camera = { n: number; program: boolean; preview: boolean };

type TallyState = {
  cameras: Camera[];
  /** The camera this person runs. */
  mine: number | null;
  /** Relay has not answered for too long, or not yet. */
  stale: boolean;
  /** The Tally screen is showing. */
  open: boolean;
  choose: (camera: number) => void;
};

let fresh: ReturnType<typeof setTimeout> | undefined;
let wasOnAir = false;

/** Buzzes and shows the camera on the lock screen as it goes live, and takes it away again. */
function follow(cameras: Camera[], mine: number | null, stale: boolean) {
  const onAir = !stale && !!cameras.find((c) => c.n === mine)?.program;
  if (onAir && !wasOnAir) Vibration.vibrate(400);
  wasOnAir = onAir;
  void (onAir && mine !== null ? showOnAir(mine) : endOnAir()).catch(() => {});
}

export const useTallyStore = create<TallyState>((set, get) => ({
  cameras: [],
  mine: null,
  stale: true,
  open: false,
  choose: (mine) => {
    set({ mine });
    follow(get().cameras, mine, get().stale);
    void SecureStore.setItemAsync(KEY, String(mine));
  },
}));

function lost() {
  clearTimeout(fresh);
  useTallyStore.setState({ stale: true });
  follow([], null, true);
}

async function read() {
  const data = await useCrewStore.getState().request<{ cameras: Camera[] }>("/crew/api/tally");
  if (!data) return;
  clearTimeout(fresh);
  fresh = setTimeout(lost, STALE_MS);
  useTallyStore.setState({ cameras: data.cameras, stale: false });
  follow(data.cameras, useTallyStore.getState().mine, false);
}

/**
 * Reads tally once a second while the Tally screen is open, or a camera is chosen. In the background only the
 * intercom keeps the app running, so without it the reading stops and nothing is left claiming "on air".
 */
export function watchTally(): () => void {
  let stopped = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  void SecureStore.getItemAsync(KEY).then((kept) => useTallyStore.setState({ mine: Number(kept) || null }));
  const run = async () => {
    const running = AppState.currentState === "active" || useTalkStore.getState().status !== "off";
    const { open, mine } = useTallyStore.getState();
    if (running && (open || mine !== null)) await read();
    else if (!running) lost();
    // The next read is planned when this one ends, so a slow Relay is never asked twice at once.
    if (!stopped) timer = setTimeout(() => void run(), 1000);
  };
  void run();
  return () => {
    stopped = true;
    clearTimeout(timer);
    lost();
    useTallyStore.setState({ cameras: [], mine: null });
  };
}
