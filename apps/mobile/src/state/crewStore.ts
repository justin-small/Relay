import { Vibration } from "react-native";
import { create } from "zustand";
import { planCallReminders, startAlerts, stopAlerts } from "../data/alerts";
import { forgetAll, recall, remember } from "../data/localDatabase";
import type { Server } from "../data/pairing";
import { defaults, loadPrefs, rekeepPrefs, savePrefs, type Prefs } from "../data/prefs";
import {
  call,
  explain,
  forgetSession,
  learnOutside,
  loadSession,
  rekeepSession,
  RelayError,
  signIn,
  signOut,
  startDemo,
  whoAmI,
  type Me,
  type Session,
} from "../data/relay";
import type {
  Channel,
  Checkin,
  Checklist,
  Message,
  Notice,
  Plan,
  PreService,
  Queued,
  Resource,
  Today,
} from "../data/types";
import { clearDrafts } from "../hooks";
import { useTalkStore } from "./talkStore";

/** What Relay last answered. Kept on the phone so it can be shown with no connection. */
type Answers = {
  me: Me | null;
  today: Today | null;
  plan: Plan | null;
  checkin: Checkin | null;
  preservice: PreService | null;
  lists: Checklist[];
  resources: Resource[];
  channels: Channel[];
  messages: Record<string, Message[]>;
  /** The newest message id seen in each channel. */
  seen: Record<string, number>;
  /** Messages written while Relay was out of reach. */
  queued: Queued[];
  editsLists: boolean;
  editsFiles: boolean;
  moderates: boolean;
};

const empty: Answers = {
  me: null,
  today: null,
  plan: null,
  checkin: null,
  preservice: null,
  lists: [],
  resources: [],
  channels: [],
  messages: {},
  seen: {},
  queued: [],
  editsLists: false,
  editsFiles: false,
  moderates: false,
};

/** More than this waiting to send means something else is wrong. */
const MAX_QUEUED = 20;

type CrewState = Answers & {
  ready: boolean;
  session: Session | null;
  channel: string;
  notices: Notice[];
  prefs: Prefs;
  /** Why Relay would not take a message written offline; it was dropped. */
  refused: string | null;
  /** Why the last call failed, or null while Relay is answering. */
  problem: string | null;
  restore: () => Promise<void>;
  signIn: (server: Server, username: string, password: string, newPassword?: string) => Promise<void>;
  signOut: () => Promise<void>;
  /** Opens the app on sample data, with no Relay. */
  tryDemo: () => Promise<void>;
  setPref: (name: keyof Prefs, on: boolean) => Promise<boolean>;
  /** One call for a screen that keeps its own answer. Null when it failed; `problem` says why. */
  request: <T>(path: string, method?: "GET" | "POST" | "PUT" | "DELETE", body?: unknown) => Promise<T | null>;
  refreshHome: () => Promise<void>;
  refreshLists: () => Promise<void>;
  refreshFiles: () => Promise<void>;
  refreshChat: () => Promise<void>;
  refreshNotices: () => Promise<void>;
  setChannel: (channel: string) => void;
  markSeen: () => void;
  send: (text: string) => Promise<boolean>;
  remove: (messageId: number) => Promise<void>;
  /** Flags someone's message for the moderators. False when Relay did not take it. */
  report: (messageId: number) => Promise<boolean>;
  /** A moderator keeps a reported message: the report is cleared. */
  keepReported: (messageId: number) => Promise<void>;
  /** Stops showing what this message's writer says. */
  block: (messageId: number) => Promise<void>;
  tick: (itemId: number, done: boolean) => Promise<void>;
  checkIn: (position?: { lat: number; lon: number; accuracy: number }) => Promise<void>;
  gotIt: (token: string) => Promise<void>;
  /** Moves a notification out of the way when it cannot be confirmed now; Relay still counts it unread. */
  putAside: (token: string) => void;
};

export const useCrewStore = create<CrewState>((set, get) => {
  /** Notifications put aside on this phone, so the next read does not bring them back. */
  const aside = new Set<string>();

  /** Keeps an answer on screen and on the phone. */
  function keep<K extends keyof Answers>(name: K, value: Answers[K]) {
    set({ [name]: value } as Partial<CrewState>);
    void remember(name, value).catch(() => {});
  }

  /** Forgets everything about the account on this phone. */
  async function forget() {
    aside.clear();
    set({ ...empty, session: null, notices: [], problem: null, refused: null });
    clearDrafts();
    await useTalkStore.getState().forget();
    await forgetAll().catch(() => {});
    await stopAlerts().catch(() => {});
  }

  /** Runs calls for the signed-in person. An ended session signs the app out. */
  async function withSession(work: (session: Session) => Promise<void>): Promise<boolean> {
    const session = get().session;
    if (!session) return false;
    try {
      await work(session);
      set({ problem: null });
      return true;
    } catch (error) {
      if (get().session !== session) return false;
      if (error instanceof RelayError && error.status === 401) {
        await forgetSession();
        await forget();
      } else {
        set({ problem: explain(error) });
      }
      return false;
    }
  }

  /** A part this account may not use answers 403: it is shown empty. */
  async function allowed<T>(request: Promise<T>): Promise<T | null> {
    try {
      return await request;
    } catch (error) {
      if (error instanceof RelayError && error.status === 403) return null;
      throw error;
    }
  }

  /** Sends what was written while Relay was out of reach, oldest first. */
  let flushing = false;
  async function flush(session: Session) {
    if (flushing) return;
    flushing = true;
    try {
      for (const message of get().queued) {
        try {
          const { channel, body, key } = message;
          await call(session, "/crew/api/chat/send", "POST", { channel, body, key });
        } catch (error) {
          // Only a refusal of the message itself drops it: anything else (restarting, module off) may pass.
          if (!(error instanceof RelayError) || (error.status !== 400 && error.status !== 403)) throw error;
          set({ refused: `Not sent: "${message.body.slice(0, 40)}". ${error.message}` });
        }
        keep("queued", get().queued.filter((q) => q.key !== message.key));
      }
    } finally {
      flushing = false;
    }
  }

  /** Lists this phone under the account in Relay. An older Relay has no such list: nothing is lost. */
  function onPhonesList(session: Session) {
    void call(session, "/crew/api/phone-app", "POST", {}).catch(() => {});
  void learnOutside(session);
  }

  /** Background checks stop at sign-out: they start again here when the switch is still on. */
  async function resumeAlerts() {
    if (get().prefs.reminders && !get().session?.demo) await startAlerts().catch(() => false);
  }

  function remind() {
    const { prefs, today, checkin } = get();
    if (prefs.reminders) void planCallReminders(today?.call?.ts ?? null, !!checkin?.arrived).catch(() => {});
  }

  return {
    ...empty,
    ready: false,
    session: null,
    channel: "team",
    notices: [],
    prefs: defaults,
    refused: null,
    problem: null,

    restore: async () => {
      const session = await loadSession().catch(() => null);
      const kept = session ? await recall().catch(() => ({})) : {};
      const prefs = await loadPrefs();
      set({ ...(kept as Partial<Answers>), prefs, session, ready: true });
      // What a locked phone must read was once kept readable only when unlocked.
      void Promise.all([rekeepSession(), rekeepPrefs(), useTalkStore.getState().rekeep()]).catch(() => {});
      if (session) {
        onPhonesList(session);
        void resumeAlerts();
      }
    },

    signIn: async (server, username, password, newPassword) => {
      const { session, me } = await signIn(server, username, password, newPassword);
      await forgetAll().catch(() => {});
      set({ ...empty, session, channel: "team", problem: null });
      keep("me", me);
      onPhonesList(session);
      await resumeAlerts();
    },

    signOut: async () => {
      const session = get().session;
      await forget();
      // Relay may be out of reach: the phone forgets the session either way.
      if (session) await signOut(session).catch(() => {});
    },

    tryDemo: async () => {
      const session = await startDemo();
      await forgetAll().catch(() => {});
      set({ ...empty, session, channel: "team", problem: null });
      keep("me", await whoAmI(session));
    },

    setPref: async (name, on) => {
      if (name === "reminders") {
        if (on && !(await startAlerts().catch(() => false))) return false;
        if (!on) await stopAlerts().catch(() => {});
      }
      const prefs = { ...get().prefs, [name]: on };
      set({ prefs });
      await savePrefs(prefs).catch(() => {});
      remind();
      return true;
    },

    request: async <T>(path: string, method: "GET" | "POST" | "PUT" | "DELETE" = "GET", body?: unknown) => {
      let data: T | null = null;
      await withSession(async (s) => {
        data = await call<T>(s, path, method, body);
      });
      return data;
    },

    refreshHome: async () => {
      await withSession(async (s) => {
        const [me, today, plan, checkin, lists] = await Promise.all([
          whoAmI(s),
          call<Today>(s, "/crew/api/today"),
          call<{ plan: Plan | null }>(s, "/crew/api/plan"),
          allowed(call<Checkin>(s, "/crew/api/checkin")),
          allowed(call<{ lists: Checklist[]; editor: boolean }>(s, "/crew/api/checklists")),
        ]);
        keep("me", me);
        keep("lists", lists?.lists ?? []);
        keep("editsLists", !!lists?.editor);
        keep("today", today);
        keep("plan", plan.plan);
        // On the church Wi-Fi, opening the app is arriving.
        keep(
          "checkin",
          checkin?.lan && !checkin.arrived
            ? await call<Checkin>(s, "/crew/api/checkin", "POST", {})
            : checkin,
        );
        remind();
        // An older Relay has no such check.
        const pre = await allowed(call<{ check: PreService | null }>(s, "/crew/api/preservice")).catch((error) => {
          if (error instanceof RelayError && error.status === 404) return null;
          throw error;
        });
        keep("preservice", pre?.check ?? null);
        await flush(s);
      });
    },

    refreshLists: async () => {
      await withSession(async (s) => {
        const data = await allowed(call<{ lists: Checklist[]; editor: boolean }>(s, "/crew/api/checklists"));
        keep("lists", data?.lists ?? []);
        keep("editsLists", !!data?.editor);
      });
    },

    refreshFiles: async () => {
      await withSession(async (s) => {
        const data = await allowed(call<{ resources: Resource[]; editor: boolean }>(s, "/crew/api/resources"));
        keep("resources", data?.resources ?? []);
        keep("editsFiles", !!data?.editor);
      });
    },

    refreshChat: async () => {
      await withSession(async (s) => {
        await flush(s);
        const data = await allowed(
          call<{ channels: Channel[]; moderator: boolean }>(s, "/crew/api/chat/channels"),
        );
        const channels = data?.channels ?? [];
        keep("channels", channels);
        keep("moderates", !!data?.moderator);
        const channel = channels.some((c) => c.id === get().channel) ? get().channel : (channels[0]?.id ?? "team");
        set({ channel });
        const histories = await Promise.all(
          // A talkback lane keeps no history here: the chat follows it live.
          channels.filter((c) => !c.lane).map(async (c) => {
            const history = await call<{ messages: Message[] }>(
              s,
              `/crew/api/chat/history?channel=${encodeURIComponent(c.id)}`,
            );
            return [c.id, history.messages] as const;
          }),
        );
        keep("messages", Object.fromEntries(histories));
      });
    },

    refreshNotices: async () => {
      await withSession(async (s) => {
        const data = await call<{ notifications: Notice[] }>(s, "/crew/api/notifications");
        const known = new Set(get().notices.map((n) => n.token));
        if (get().prefs.pages && data.notifications.some((n) => !known.has(n.token))) Vibration.vibrate([0, 500, 250, 500]);
        set({ notices: data.notifications.filter((n) => !aside.has(n.token)) });
      });
    },

    setChannel: (channel) => {
      set({ channel });
      void get().refreshChat();
    },

    markSeen: () => {
      const { channel, messages, seen } = get();
      const newest = messages[channel]?.at(-1)?.id;
      if (newest && newest !== seen[channel]) keep("seen", { ...seen, [channel]: newest });
    },

    send: async (text) => {
      const body = text.trim();
      const { session, channel, queued } = get();
      if (!body || !session) return false;
      set({ refused: null });
      // Relay ignores a repeat of this key, so a message it took before the line dropped is not posted twice.
      const key = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
      try {
        await call(session, "/crew/api/chat/send", "POST", { channel, body, key });
      } catch (error) {
        // Out of reach: keep it and send it later. Anything Relay refused stays in the box.
        const offline = (error as { code?: string })?.code === "ERR_NETWORK";
        if (!offline || queued.length >= MAX_QUEUED) {
          set({ problem: explain(error) });
          return false;
        }
        const ts = Math.floor(Date.now() / 1000);
        keep("queued", [...queued, { key, channel, body, ts }]);
        set({ problem: explain(error) });
        return true;
      }
      await get().refreshChat();
      return true;
    },

    remove: async (messageId) => {
      const done = await get().request(`/crew/api/chat/message/${messageId}`, "DELETE");
      if (done) await get().refreshChat();
    },

    report: async (messageId) => {
      const done = await get().request(`/crew/api/chat/report/${messageId}`, "POST", {});
      if (done) await get().refreshChat();
      return !!done;
    },

    keepReported: async (messageId) => {
      const done = await get().request(`/crew/api/chat/report/${messageId}`, "DELETE");
      if (done) await get().refreshChat();
    },

    block: async (messageId) => {
      const done = await get().request(`/crew/api/chat/block/${messageId}`, "POST", {});
      if (done) await get().refreshChat();
    },

    tick: async (itemId, done) => {
      await withSession(async (s) => {
        const data = await call<{ lists: Checklist[] }>(s, `/crew/api/checklists/item/${itemId}`, "PUT", { done });
        keep("lists", data.lists);
      });
    },

    checkIn: async (position) => {
      await withSession(async (s) => {
        keep("checkin", await call<Checkin>(s, "/crew/api/checkin", "POST", position ?? {}));
        remind();
      });
    },

    gotIt: async (token) => {
      const done = await withSession(async (s) => {
        await call(s, `/crew/notification/${token}`, "POST");
      });
      if (done) set((state) => ({ notices: state.notices.filter((n) => n.token !== token) }));
    },

    putAside: (token) => {
      aside.add(token);
      set((state) => ({ notices: state.notices.filter((n) => n.token !== token), problem: null }));
    },
  };
});
