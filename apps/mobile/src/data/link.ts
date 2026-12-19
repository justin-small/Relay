import PinnedHttp, { type LinkEvent } from "../../modules/relay-pinned-http";
import { userAgent } from "./agent";
import { at, trustFor, type Session } from "./relay";

// Connections that stay open, pinned to Relay's certificate like every other call: WebSockets (the intercom and
// its audio signalling) and event streams (chat, talkback).

const handlers = new Map<number, (event: LinkEvent) => void>();
let last = 0;
let listening = false;

function listen() {
  if (listening) return;
  listening = true;
  PinnedHttp.addListener("onLink", (event) => handlers.get(event.id)?.(event));
}

export type Link = {
  send: (data: string | Uint8Array) => void;
  close: (code?: number, reason?: string) => void;
};

/** Opens `url` (on the session's Relay) and reports what happens until it closes. */
export function openLink(session: Session, url: string, socket: boolean, on: (event: LinkEvent) => void): Link {
  listen();
  const id = ++last;
  handlers.set(id, (event) => {
    if (event.type === "close") handlers.delete(id);
    on(event);
  });
  const opened = userAgent()
    .then((agent) =>
      PinnedHttp.open(
        id,
        {
          url,
          fingerprint: trustFor(session, url),
          // Relay refuses a socket whose Origin is not the host it was opened on.
          headers: {
            Cookie: session.cookie,
            Origin: url.replace(/^wss:/, "https:").split("/").slice(0, 3).join("/"),
            "User-Agent": agent,
          },
        },
        socket,
      ),
    )
    .catch(() => handlers.get(id)?.({ id, type: "close", code: 1006, reason: "" }));
  return {
    send: (data) => {
      void opened.then(() =>
        typeof data === "string" ? PinnedHttp.send(id, data) : PinnedHttp.sendBinary(id, toBase64(data)),
      );
    },
    close: (code = 1000, reason = "") => void opened.then(() => PinnedHttp.close(id, code, reason)),
  };
}

export function toBase64(bytes: Uint8Array): string {
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(text);
}

export function fromBase64(text: string): Uint8Array {
  const raw = atob(text);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  return bytes;
}

/** A longer line than this is not one of Relay's: the stream starts again. */
const MAX_PENDING = 1024 * 1024;

/**
 * Follows an event stream, giving each message's JSON to `on`, and reconnects until stopped. `onState` hears
 * whether the stream is up.
 */
export function follow(
  session: Session,
  path: string,
  on: (message: unknown) => void,
  onState: (up: boolean) => void = () => {},
): () => void {
  let link: Link | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let stopped = false;
  let tries = 0;

  function open() {
    // Bytes held until a line ends, so a character split across two chunks is read whole.
    let pending = "";
    link = openLink(session, at(session).origin + path, false, (event) => {
      if (stopped) return;
      if (event.type === "open") {
        tries = 0;
        onState(true);
      } else if (event.type === "binary" && event.data) {
        pending += atob(event.data);
        const frames = pending.split("\n\n");
        pending = frames.pop() ?? "";
        if (pending.length > MAX_PENDING) return link?.close();
        for (const frame of frames) {
          if (!frame.startsWith("data: ")) continue;
          try {
            on(JSON.parse(utf8(frame.slice(6))));
          } catch {
            // Not one of ours.
          }
        }
      } else if (event.type === "close") {
        onState(false);
        tries = Math.min(tries + 1, 10);
        timer = setTimeout(open, 1000 * tries);
      }
    });
  }

  open();
  return () => {
    stopped = true;
    clearTimeout(timer);
    link?.close();
  };
}

/** `atob` gives one character for each byte: read those bytes as UTF-8. */
function utf8(bytes: string): string {
  return decodeURIComponent(bytes.replace(/[\s\S]/g, (c) => `%${c.charCodeAt(0).toString(16).padStart(2, "0")}`));
}

// ---- a WebSocket over the pinned connection, for LiveKit, which makes its own

type Listener = (event: never) => void;

class PinnedSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;

  readyState = 0;
  binaryType = "arraybuffer";
  readonly protocol = "";
  readonly extensions = "";
  readonly bufferedAmount = 0;
  onopen: Listener | null = null;
  onmessage: Listener | null = null;
  onclose: Listener | null = null;
  onerror: Listener | null = null;
  private listeners = new Map<string, Set<Listener>>();
  private link: Link;

  constructor(
    session: Session,
    readonly url: string,
  ) {
    this.link = openLink(session, url, true, (event) => {
      if (event.type === "open") {
        this.readyState = 1;
        this.emit("open", {});
      } else if (event.type === "text") {
        this.emit("message", { data: event.data });
      } else if (event.type === "binary") {
        this.emit("message", { data: fromBase64(event.data ?? "").buffer });
      } else {
        const failed = this.readyState !== 2 && event.code === 1006;
        this.readyState = 3;
        if (failed) this.emit("error", {});
        this.emit("close", { code: event.code ?? 1006, reason: event.reason ?? "", wasClean: !failed });
      }
    });
  }

  private emit(type: "open" | "message" | "close" | "error", event: object) {
    const full = { type, target: this, ...event } as never;
    this[`on${type}`]?.(full);
    this.listeners.get(type)?.forEach((listener) => listener(full));
  }

  addEventListener(type: string, listener: Listener) {
    const set = this.listeners.get(type) ?? new Set();
    this.listeners.set(type, set.add(listener));
  }

  removeEventListener(type: string, listener: Listener) {
    this.listeners.get(type)?.delete(listener);
  }

  send(data: string | ArrayBuffer | Uint8Array) {
    if (this.readyState !== 1) return;
    this.link.send(typeof data === "string" || data instanceof Uint8Array ? data : new Uint8Array(data));
  }

  close(code?: number, reason?: string) {
    if (this.readyState > 1) return;
    this.readyState = 2;
    this.link.close(code, reason);
  }
}

let pinned: Session | null = null;
let installed = false;

/** From here on, a WebSocket to this Relay goes over the pinned connection. Others are left alone. */
export function pinSockets(session: Session | null) {
  pinned = session;
  if (installed) return;
  installed = true;
  const Original = globalThis.WebSocket;
  function RelayWebSocket(url: string, protocols?: string | string[]) {
    const ours = pinned && url.startsWith(pinned.origin.replace(/^https:/, "wss:") + "/");
    return ours && pinned ? new PinnedSocket(pinned, url) : new Original(url, protocols);
  }
  Object.assign(RelayWebSocket, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });
  globalThis.WebSocket = RelayWebSocket as unknown as typeof WebSocket;
}
