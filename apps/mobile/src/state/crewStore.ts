import { create } from "zustand";
import * as Crypto from "expo-crypto";
import {
  loadCachedMessages,
  loadChecklistState,
  queueOutgoingMessage,
  saveChecklistState,
  seedChurchCache,
  type CachedMessage,
} from "../data/localDatabase";

export type Message = CachedMessage;

type CrewState = {
  displayName: string;
  churchName: string;
  connection: "Sample" | "Offline";
  channel: string;
  messages: Message[];
  checklist: Record<string, boolean>;
  talkChannel: string;
  talking: boolean;
  pageAcknowledged: boolean;
  openingSample: boolean;
  storageError: string | null;
  openSampleChurch: () => Promise<boolean>;
  sendMessage: (text: string) => Promise<void>;
  toggleChecklist: (item: string) => Promise<void>;
  setChannel: (channel: string) => void;
  setTalkChannel: (channel: string) => void;
  setTalking: (talking: boolean) => void;
  toggleTalking: () => void;
  acknowledgePage: () => void;
};

export const checklistItems = [
  "White balance to the stage wash",
  "Frame the pulpit wide and tight",
  "Record card in, 1 hour free",
  "Batteries charged and in",
  "Tripod level",
  "Camera card formatted",
  "Lens clean",
];

const churchId = "sample-grace-church";
const sampleMessages = [
  { id: "sample-1", channelId: "production", authorId: null, authorName: "Dev Shah", body: "Camera 3 is back online.", at: "08:05" },
  { id: "sample-2", channelId: "production", authorId: null, authorName: "Priya Nair", body: "Ready for rehearsal.", at: "08:07" },
  { id: "sample-3", channelId: "everyone", authorId: null, authorName: "Maya Chen", body: "Good morning! The team huddle is at 8:45.", at: "08:12" },
  { id: "sample-4", channelId: "everyone", authorId: "sample-user", authorName: "You", body: "See you there.", at: "08:13" },
  { id: "sample-5", channelId: "camera-ops", authorId: null, authorName: "Dev Shah", body: "Camera 3 is ready on the center aisle.", at: "08:18" },
];

function sampleTimestamp(time: string): string {
  const date = new Date();
  const [hourText, minuteText] = time.split(":");
  date.setHours(Number(hourText), Number(minuteText), 0, 0);
  return date.toISOString();
}

export const useCrewStore = create<CrewState>((set, get) => ({
  displayName: "Maya Okafor",
  churchName: "Grace Church",
  connection: "Offline",
  channel: "Everyone",
  messages: [],
  checklist: {},
  talkChannel: "Production",
  talking: false,
  pageAcknowledged: false,
  openingSample: false,
  storageError: null,
  openSampleChurch: async () => {
    if (get().openingSample) return false;
    set({ openingSample: true, storageError: null });
    try {
      const now = new Date().toISOString();
      await seedChurchCache(
        { id: churchId, displayName: "Grace Church", serverOrigin: "sample://local", createdAt: now },
        [
          { id: "everyone", name: "Everyone" },
          { id: "production", name: "Production" },
          { id: "camera-ops", name: "Camera ops" },
        ],
        sampleMessages.map((message) => ({ ...message, createdAt: sampleTimestamp(message.at) })),
        checklistItems.map((title) => ({
          id: title,
          title,
          completed: ["Batteries charged and in", "Tripod level", "Camera card formatted", "Lens clean"].includes(title),
        })),
      );
      const [messages, checklist] = await Promise.all([
        loadCachedMessages(churchId),
        loadChecklistState(churchId),
      ]);
      set({ messages, checklist, connection: "Sample", openingSample: false });
      return true;
    } catch (error) {
      console.error("[Relay Crew] Could not open encrypted sample storage", error);
      const detail = error instanceof Error ? error.message : String(error);
      set({
        openingSample: false,
        storageError: __DEV__
          ? `Could not open encrypted local sample: ${detail}`
          : "Could not open the encrypted local sample. Please restart the app and try again.",
      });
      return false;
    }
  },
  sendMessage: async (raw) => {
    const text = raw.trim();
    const state = get();
    if (!text || state.connection !== "Sample") return;
    const id = Crypto.randomUUID();
    const createdAt = new Date().toISOString();
    const channelId = state.channel === "Everyone" ? "everyone" : state.channel === "Production" ? "production" : "camera-ops";
    const message: Message = {
      id,
      channel: state.channel,
      author: "You",
      time: new Date(createdAt).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }),
      text,
      mine: true,
      deliveryState: "pending",
    };
    try {
      await queueOutgoingMessage({ id, churchId, channelId, authorId: "sample-user", authorName: "You", body: text, createdAt });
      set((current) => ({ messages: [...current.messages, message], storageError: null }));
    } catch {
      set({ storageError: "Message could not be saved on this device." });
    }
  },
  toggleChecklist: async (item) => {
    const previous = get().checklist[item] ?? false;
    const completed = !previous;
    set((state) => ({ checklist: { ...state.checklist, [item]: completed }, storageError: null }));
    try {
      await saveChecklistState(churchId, item, item, completed);
    } catch {
      set((state) => ({ checklist: { ...state.checklist, [item]: previous }, storageError: "Checklist change could not be saved on this device." }));
    }
  },
  setChannel: (channel) => set({ channel }),
  setTalkChannel: (talkChannel) => set({ talkChannel }),
  setTalking: (talking) => set({ talking }),
  toggleTalking: () => set((state) => ({ talking: !state.talking })),
  acknowledgePage: () => set({ pageAcknowledged: true }),
}));
