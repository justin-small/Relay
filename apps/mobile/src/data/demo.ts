// A pretend Relay held in this phone's memory, so the app can be tried (and reviewed by the app
// stores) with no server. It answers the same paths as Relay, so no screen knows the difference.
// Changes last until the app is closed or the demo is left.
import type { Message, Notice, Resource, Sent, Template } from "./types";

export type DemoAnswer = { status: number; body: unknown };

const ME = {
  id: 1,
  username: "demo",
  name: "Alex Rivera",
  role: "Front of House",
  must_change_password: false,
  permissions: ["crew.activity"],
};

const BUILDINGS = [
  { ref: "building:relay:main", name: "Main Sanctuary", role: "Front of House" },
  { ref: "building:relay:youth", name: "Youth Sanctuary", role: "operator" },
];

const TEAMS = [{ name: "Production", people: 4 }];

const PEOPLE = [
  { id: 1, name: ME.name },
  { id: 2, name: "Jordan Lee" },
  { id: 3, name: "Sam Okafor" },
  { id: 4, name: "Priya Shah" },
];

const POSITIONS = ["Front of House", "Cameras", "Lighting"];
const PICKS = POSITIONS.map((label) => ({ ref: label, label }));

const channels = [
  { id: "team", title: "Production" },
  { id: "all", title: "Everyone" },
];

type State = ReturnType<typeof seed>;

function seed(now: number) {
  let id = 100;
  const nextId = () => ++id;
  const items = (...texts: string[]) => texts.map((text) => ({ id: nextId(), text }));
  const said = (user_id: number, minutesAgo: number, body: string): Message => ({
    id: nextId(),
    user_id,
    author: PEOPLE.find((p) => p.id === user_id)?.name ?? "Relay",
    body,
    ts: now - minutesAgo * 60,
  });
  const templates: Template[] = [
    {
      id: nextId(),
      title: "Sound check",
      position: "Front of House",
      position_ref: "Front of House",
      items: items("Fresh batteries in wireless mics", "Line check every channel", "Monitor mixes with the band", "Start the recording"),
    },
    {
      id: nextId(),
      title: "Before you leave",
      position: "",
      position_ref: "",
      items: items("Mics back on charge", "Desk scene saved", "Lights to house preset"),
    },
  ];
  const done = new Map<number, number>();
  const first = templates[0]?.items[0];
  if (first) done.set(first.id, now - 600);
  const resources: Resource[] = [
    { id: nextId(), position: "Front of House", kind: "file", title: "Stage plot", url: null, ext: "txt" },
    { id: nextId(), position: "", kind: "file", title: "Sunday run sheet", url: null, ext: "txt" },
    { id: nextId(), position: "", kind: "link", title: "Planning Center", url: "https://www.planningcenter.com", ext: null },
  ];
  const notifications: Sent["notifications"] = [];
  const waiting: Notice[] = [
    {
      token: "welcome",
      message: "This is a notification from your team lead. It fills the screen until you tap Got it.",
      sender: "Jordan Lee",
      sent_ts: now - 60,
    },
  ];
  return {
    nextId,
    templates,
    done,
    resources,
    notifications,
    waiting,
    arrived: null as number | null,
    blocked: [] as { user_id: number; name: string }[],
    messages: {
      team: [
        said(2, 34, "Morning team. Band is loading in now."),
        said(3, 21, "Camera 2 is up. Can someone check my comms?"),
        said(4, 8, "House lights are at the walk-in look."),
      ],
      all: [said(2, 120, "Coffee is in the green room.")],
    } as Record<string, Message[]>,
  };
}

let state: State | null = null;

/** Puts the sample data back as it started. */
export function resetDemo(): void {
  state = null;
}

/** The words inside a sample file. */
export function demoFile(path: string): string {
  const id = Number(/resources\/(\d+)\/file/.exec(path)?.[1]);
  const title = state?.resources.find((r) => r.id === id)?.title ?? "Sample file";
  return `${title}\n\nThis is a sample file from the Relay Crew demo. With your church's Relay, the files your team shares open here.\n`;
}

/** What Relay would answer to one call. */
export function demoAnswer(path: string, method: string, body?: unknown, now = Math.floor(Date.now() / 1000)): DemoAnswer {
  state ??= seed(now);
  const s = state;
  const [route = "", query = ""] = path.split("?");
  const params = new URLSearchParams(query);
  const sent = (body ?? {}) as Record<string, unknown>;
  const text = (key: string) => String(sent[key] ?? params.get(key) ?? "").trim();
  const ok = (value: unknown = { ok: true }): DemoAnswer => ({ status: 200, body: value });
  const lists = () =>
    s.templates.map((t) => ({
      id: t.id,
      title: t.title,
      position: t.position,
      items: t.items.map((i) => ({ ...i, done_ts: s.done.get(i.id) ?? null })),
    }));
  const templates = () => ({ templates: s.templates, picks: PICKS, all: true });
  const checkin = () => ({ arrived: !!s.arrived, ts: s.arrived, lan: false, geofence: true });
  const call = now + 45 * 60;
  const last = Number(/\/(\d+)$/.exec(route)?.[1]);
  const at = route.replace(/\/\d+$/, "/:id").replace(/^\/crew\/notification\/.+$/, "/crew/notification/:token");

  switch (`${method} ${at}`) {
    case "GET /api/admin/me/outside":
      return ok({ url: "" });
    case "GET /api/admin/me":
      return ok({ user: ME, permissions: ["crew.page"], buildings: BUILDINGS });
    case "GET /crew/api/today":
      return ok({ running: true, teams: ["Production"], role: ME.role, zone: null, call: { ts: call, team: "Production" } });
    case "GET /crew/api/preservice":
      return ok({
        check: {
          routes: [{ label: "Stage sends", state: "ok" }],
          ready: [{ label: "Wireless mics", rows: [{ name: "Vocal 2", ok: false, detail: "Battery 15%" }] }],
          modules: [],
        },
      });
    case "GET /crew/api/plan": {
      const item = (title: string, minutes: number, stage: string | null) => ({ title, kind: "item", planned: now + minutes * 60, state: stage });
      const start = new Date((now + 75 * 60) * 1000);
      return ok({
        plan: {
          title: "Sunday Gathering",
          time: `${start.getHours()}${String(start.getMinutes()).padStart(2, "0")}`,
          zone: null,
          items: [
            item("Band rehearsal", -20, "done"),
            item("Sound check", -5, "current"),
            item("Team huddle", 20, null),
            item("Doors open", 45, null),
            item("Welcome", 75, null),
            item("Message", 100, null),
          ],
          notes: [{ category: "Audio", teams: ["Production"], text: "Guest speaker uses the headset mic." }],
        },
      });
    }
    case "POST /crew/api/phone-app":
      return ok();
    case "GET /crew/api/tally":
      return ok({
        cameras: [1, 2, 3].map((n) => ({ n, program: n === 1, preview: n === 2 })),
      });
    case "GET /crew/api/activity":
      return ok({
        entries: [
          { id: 2, at: new Date((now - 600) * 1000).toISOString(), actor_name: "Jordan Lee", summary: "Checked in" },
          { id: 1, at: new Date((now - 1800) * 1000).toISOString(), actor_name: ME.name, summary: "Sent a chat message" },
        ],
        more: false,
      });
    case "GET /crew/api/checkin":
      return ok(checkin());
    case "POST /crew/api/checkin":
      s.arrived ??= now;
      return ok(checkin());
    case "GET /crew/api/checklists":
      return ok({ lists: lists(), editor: true });
    case "PUT /crew/api/checklists/item/:id":
      if (sent.done) s.done.set(last, now);
      else s.done.delete(last);
      return ok({ lists: lists() });
    case "GET /crew/api/checklists/templates":
      return ok(templates());
    case "POST /crew/api/checklists/templates":
    case "PUT /crew/api/checklists/templates/:id": {
      const old = s.templates.find((t) => t.id === last);
      const entries = Array.isArray(sent.items) ? sent.items.map((i) => String(i).trim()).filter(Boolean) : [];
      const next: Template = {
        id: old?.id ?? s.nextId(),
        title: text("title"),
        position: text("position"),
        position_ref: text("position_ref"),
        items: entries.map((entry) => old?.items.find((i) => i.text === entry) ?? { id: s.nextId(), text: entry }),
      };
      s.templates = old ? s.templates.map((t) => (t === old ? next : t)) : [...s.templates, next];
      return ok(templates());
    }
    case "DELETE /crew/api/checklists/templates/:id":
      s.templates = s.templates.filter((t) => t.id !== last);
      return ok(templates());
    case "GET /crew/api/resources":
      return ok({ resources: s.resources, editor: true });
    case "GET /crew/api/resources/manage":
      return ok({ resources: s.resources, picks: PICKS, all: true });
    case "POST /crew/api/resources/link":
      s.resources = [...s.resources, { id: s.nextId(), position: text("position"), kind: "link", title: text("title"), url: text("url"), ext: null }];
      return ok();
    case "POST /crew/api/resources/file":
      s.resources = [...s.resources, { id: s.nextId(), position: text("position"), kind: "file", title: text("title"), url: null, ext: "txt" }];
      return ok();
    case "DELETE /crew/api/resources/:id":
      s.resources = s.resources.filter((r) => r.id !== last);
      return ok();
    case "GET /crew/api/chat/channels":
      return ok({ channels, moderator: true });
    case "GET /crew/api/chat/history":
      return ok({
        messages: (s.messages[params.get("channel") ?? ""] ?? []).filter((m) => !s.blocked.some((b) => b.user_id === m.user_id)),
      });
    case "POST /crew/api/chat/report/:id":
    case "DELETE /crew/api/chat/report/:id":
      for (const m of Object.values(s.messages).flat()) {
        if (m.id === last) m.reports = method === "POST" ? 1 : undefined;
      }
      return ok();
    case "POST /crew/api/chat/block/:id": {
      const from = Object.values(s.messages).flat().find((m) => m.id === last);
      if (from?.user_id && !s.blocked.some((b) => b.user_id === from.user_id)) {
        s.blocked = [...s.blocked, { user_id: from.user_id, name: from.author }];
      }
      return ok();
    }
    case "DELETE /crew/api/chat/block/:id":
      s.blocked = s.blocked.filter((b) => b.user_id !== last);
      return ok();
    case "GET /crew/api/chat/blocks":
      return ok({ blocked: s.blocked });
    case "POST /crew/api/chat/send": {
      const channel = text("channel");
      const message = { id: s.nextId(), user_id: ME.id, author: ME.name, body: text("body"), ts: now };
      s.messages[channel] = [...(s.messages[channel] ?? []), message];
      return ok();
    }
    case "DELETE /crew/api/chat/message/:id":
      for (const [channel, messages] of Object.entries(s.messages)) {
        s.messages[channel] = messages.filter((m) => m.id !== last);
      }
      return ok();
    case "GET /crew/api/notifications":
      return ok({ notifications: s.waiting });
    case "POST /crew/notification/:token":
      s.waiting = s.waiting.filter((n) => !route.endsWith(`/${n.token}`));
      return ok();
    case "GET /api/admin/crew/arrivals": {
      const person = (name: string, arrived_ts: number | null, stage: "arrived" | "late_arrival" | "waiting") => ({
        name,
        teams: ["Production"],
        call_ts: call,
        arrived_ts,
        state: stage,
      });
      const people = [
        person(ME.name, s.arrived, s.arrived ? "arrived" : "waiting"),
        person("Jordan Lee", now - 1500, "arrived"),
        person("Sam Okafor", now - 900, "arrived"),
        person("Priya Shah", null, "waiting"),
      ];
      return ok({ arrived: people.filter((p) => p.arrived_ts).length, total: people.length, people });
    }
    case "GET /api/admin/crew/checklists": {
      const mine = lists().map((l) => ({
        id: l.id,
        title: l.title,
        done: l.items.filter((i) => i.done_ts).length,
        total: l.items.length,
        open: l.items.filter((i) => !i.done_ts).map((i) => i.text),
      }));
      return ok({
        done: mine.reduce((sum, l) => sum + l.done, 0),
        total: mine.reduce((sum, l) => sum + l.total, 0),
        people: [{ user_id: ME.id, name: ME.name, lists: mine }],
      });
    }
    case "GET /api/admin/crew/notifications":
      return ok({ notifications: s.notifications, targets: { people: PEOPLE, teams: TEAMS } });
    case "POST /api/admin/crew/notifications": {
      const teams = Array.isArray(sent.teams) ? sent.teams : [];
      const users = Array.isArray(sent.users) ? sent.users : [];
      const to = teams.length ? PEOPLE : PEOPLE.filter((p) => users.includes(p.id));
      const id = s.nextId();
      s.notifications = [
        { id, message: text("message"), sent_ts: now, people: to.map((p) => ({ ...p, state: "waiting" as const })) },
        ...s.notifications,
      ];
      // Sent to yourself too, it arrives here, so the whole round trip can be seen.
      if (to.some((p) => p.id === ME.id)) {
        s.waiting = [...s.waiting, { token: `demo-${id}`, message: text("message"), sender: ME.name, sent_ts: now }];
      }
      return ok({ people: to.length, unmatched: [] });
    }
    default:
      return { status: 404, body: { detail: "That is not part of the demo." } };
  }
}
