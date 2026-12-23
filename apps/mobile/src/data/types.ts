export type Arrivals = {
  arrived: number;
  total: number;
  people: {
    name: string;
    teams: string[];
    call_ts: number | null;
    arrived_ts: number | null;
    state: "arrived" | "late_arrival" | "overdue" | "waiting" | "no_account";
  }[];
};

export type ChecklistBoard = {
  done: number;
  total: number;
  people: {
    user_id: number;
    name: string;
    lists: { id: number; title: string; done: number; total: number; open: string[] }[];
  }[];
};

export type Sent = {
  notifications: {
    id: number;
    message: string;
    sent_ts: number;
    people: { id: number; name: string; state: "confirmed" | "waiting" | "no_phone" }[];
  }[];
  targets: {
    people: { id: number; name: string }[];
    teams: { name: string; people: number }[];
  };
};

export type Template = {
  id: number;
  title: string;
  position: string;
  position_ref: string;
  items: { id: number; text: string }[];
};

export type Templates = {
  templates: Template[];
  picks: { ref: string; label: string }[];
  all: boolean;
};

export type Queued = { key: string; channel: string; body: string; ts: number };

export type Today = {
  running: boolean;
  teams: string[];
  role: string;
  zone: string | null;
  call: { ts: number; team: string } | null;
};

export type PlanItem = {
  title: string;
  kind: string;
  planned: number | null;
  state: string | null;
};

export type Plan = {
  title: string;
  time: string | null;
  zone: string | null;
  items: PlanItem[];
  notes: { category: string; teams: string[]; text: string }[];
};

export type Checkin = {
  arrived: boolean;
  ts: number | null;
  lan: boolean;
  geofence: boolean;
};

export type Checklist = {
  id: number;
  title: string;
  position: string;
  items: { id: number; text: string; done_ts: number | null }[];
};

export type Resource = {
  id: number;
  position: string;
  kind: "file" | "link" | "embed";
  title: string;
  url: string | null;
  ext: string | null;
};

export type Channel = { id: string; title: string; lane?: string };

/** Someone this person blocked in chat. */
export type Blocked = { user_id: number; name: string };

export type Message = {
  /** How many people reported it. Relay says only to moderators. */
  reports?: number;
  id: number;
  user_id: number | null;
  author: string;
  body: string;
  ts: number;
};

export type Notice = {
  token: string;
  message: string;
  sender: string | null;
  sent_ts: number;
};

/** The booth's pre-service check, read only. */
export type PreService = {
  routes: { label: string; state: string }[];
  ready: { label: string; rows: { name: string; ok: boolean; detail: string }[] }[];
  modules: { name: string; health: string }[];
};
