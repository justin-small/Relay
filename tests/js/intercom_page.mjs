/*
 * Just enough of a browser to run an intercom phone page's own script in node: elements by id, a socket the test
 * speaks for, and storage. Timers are node's, so a test can drive them with t.mock.timers.
 */

import { readFileSync } from "node:fs";
import vm from "node:vm";

export function element(tag = "div") {
  const classes = new Set();
  const el = {
    tagName: tag.toUpperCase(), hidden: false, disabled: false, value: "", checked: false, dataset: {}, style: {}, children: [], listeners: {},
    classList: {
      add: (c) => classes.add(c), remove: (c) => classes.delete(c), contains: (c) => classes.has(c),
      toggle: (c, on) => (on ? classes.add(c) : classes.delete(c)),
    },
    addEventListener: (name, f) => { (el.listeners[name] ||= []).push(f); },
    removeEventListener: () => {},
    fire: (name, ev = { preventDefault() {} }) => (el.listeners[name] || []).forEach((f) => f(ev)),
    setAttribute: () => {},
    append: (...c) => el.children.push(...c),
    appendChild: (c) => el.children.push(c),
    closest: () => ({ hidden: false }),
    remove: () => {},
    focus: () => {},
    play: async () => {},
  };
  let text = "";
  Object.defineProperty(el, "textContent", { get: () => text, set: (v) => { text = String(v); el.children = []; } });
  return el;
}

const storage = (seed = {}) => {
  const kept = new Map(Object.entries(seed));
  return { getItem: (k) => kept.get(k) ?? null, setItem: (k, v) => kept.set(k, String(v)), removeItem: (k) => kept.delete(k) };
};

/** Let the page's own promises run. */
export const settle = async () => { for (let i = 0; i < 20; i++) await Promise.resolve(); };

/** `first` names scripts the page's template loads ahead of `script`. */
export function load(script, { stored = {}, extra = {}, data = {}, first = [] } = {}) {
  const ids = new Map();
  const sockets = [];
  class Socket {
    constructor(url) { this.url = url; this.readyState = 1; this.sent = []; sockets.push(this); }
    send(text) { this.sent.push(JSON.parse(text)); }
    close() { this.readyState = 3; }
    /** The server says something. */
    hear(message) { this.onmessage({ data: JSON.stringify(message) }); }
    /** The server (or the network) ends it. */
    end(code) { this.readyState = 3; this.onclose({ code }); }
    types() { return this.sent.map((m) => m.type); }
  }
  const byId = (id) => { if (!ids.has(id)) ids.set(id, element()); return ids.get(id); };
  const track = { enabled: true, readyState: "live", label: "", clone: () => ({ ...track }), stop: () => {} };
  const heard = element("document");
  const window = element("window");
  const document = {
    getElementById: byId, createElement: element, querySelectorAll: () => [], addEventListener: heard.addEventListener, fire: heard.fire,
    body: element("body"), hidden: false,
  };
  Object.assign(document.body.dataset, data);
  const page = {
    document, WebSocket: Socket, localStorage: storage(stored), sessionStorage: storage(),
    location: { protocol: "https:", host: "church.test", reload: () => {} },
    navigator: { userAgent: "test", mediaDevices: { getUserMedia: async () => ({ getAudioTracks: () => [track], getTracks: () => [track] }) } },
    performance: { now: () => 0 },
    addEventListener: window.addEventListener, fire: window.fire,
    setTimeout: (...a) => setTimeout(...a), clearTimeout: (t) => clearTimeout(t),
    setInterval: (...a) => setInterval(...a), clearInterval: (t) => clearInterval(t),
    Date: { now: () => Date.now() },
    relayUI: { el: (tag, props = {}) => { const e = element(tag); const { text, ...rest } = props; Object.assign(e, rest); if (text !== undefined) e.textContent = text; return e; },
      say: () => {} },
    ...extra,
  };
  page.window = page;
  vm.createContext(page);
  // The sandbox has its own Date; the page must see node's, so mocked time reaches it.
  page.Date = { now: () => Date.now() };
  for (const file of [...first, script]) vm.runInContext(readFileSync(new URL(file, import.meta.url), "utf8"), page);
  return { page, document, $: byId, sockets, track, socket: () => sockets[sockets.length - 1] };
}
