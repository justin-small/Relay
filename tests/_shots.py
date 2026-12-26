"""Pictures of a page that come out the same every time, and how two of them are compared.

A running Relay is never still: clocks tick, meters move, addresses differ from computer to computer. `STILL` is put into
each page before its own scripts run, and gives the driver `__still.freeze()`, which stops the page's timers and live
streams, and `__still.plain()`, which rewrites what cannot repeat (times, dates, addresses, fingerprints) to fixed text of
the same kind. The layout, colours and every other word stay as Relay drew them.
"""
from __future__ import annotations

import json
import socket
from dataclasses import dataclass
from pathlib import Path

from PIL import Image, ImageChops

# A channel must differ by more than this to count: below it is the rounding of one graphics driver against another.
FAINT = 24
# And this many pixels must differ. A changed letter in body text is about 40.
ENOUGH = 20

CAPTIONS = {
    "ENGLISH": ["Good morning, and welcome to Grace Hill.", "It is good to be together today.", "Please find a seat, we are about to begin."],
    "SPANISH": ["Buenos días y bienvenidos a Grace Hill.", "Es bueno estar juntos hoy.", "Tomen asiento, estamos por comenzar."],
}

STILL = r"""(() => {
  // The caption builder's preview types sample words for ever: it gets the same few steps every time, and then waits.
  const STEPS = 9, demo = /[?&]demo=1/.test(location.search);
  let frozen = false, waiting = 0, last = performance.now(), steps = 0;
  const touch = () => { last = performance.now(); };
  const held = f => typeof f === 'function' ? function (...a) { if (!frozen) return f.apply(this, a); } : f;
  // A part of the page that was not in front yet while it loaded looks again within a second. Here it does so
  // sooner, and the page is not ready before that.
  let again = 0;
  for (const name of ['setTimeout', 'setInterval', 'requestAnimationFrame']) {
    const real = window[name].bind(window);
    window[name] = (f, ...rest) => {
      if (name === 'setTimeout' && document.readyState !== 'complete' && rest[0] <= 1000) {
        rest[0] = Math.min(rest[0], 200); again = Math.max(again, performance.now() + rest[0] + 50);
      }
      return real(held(f), ...rest);
    };
  }
  addEventListener('click', touch, true);                       // a page often answers a click a moment later
  if (demo) {
    const every = window.setInterval;
    window.setInterval = (f, ms, ...rest) => every((...a) => { if (steps < STEPS) { steps++; f(...a); } }, Math.min(ms, 20), ...rest);
  }
  const realFetch = window.fetch.bind(window);
  window.fetch = async (...a) => {
    waiting++; touch();
    try { const r = await realFetch(...a); if (frozen) await new Promise(() => {}); return r; } finally { waiting--; touch(); }
  };
  // The computer the test runs on: its names and addresses, its network ports and its sound cards. A page is told of one made-up
  // computer instead, with one address, one port and one sound card, so that a picture neither depends on the real one nor shows it.
  const OWN = __OWN__.map(name => [new RegExp('(?<![\\w.-])' + name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + '(?![\\w-]|\\.\\d)', 'gi'),
                                   /^[\d.]+$|:/.test(name) ? '192.0.2.10' : 'relay-computer']);
  const elsewhere = s => { for (const [name, instead] of OWN) s = s.replace(name, instead); return s; };
  const CARD = [{ index: 0, name: 'Booth interface', label: 'Booth interface', value: 'Booth interface', channels: 2, default: true, rate: 48000 }];
  const INPUTS = [1, 2].map(n => ({ id: 9000 + n, ref: `channel:relay:${9000 + n}`, kind: 'audio', name: '', note: '', shown: `Booth interface ${n}`,
    gear_name: `Booth interface ${n}`, can_device: false, missing: false, providers: ['portaudio'], direction: 'source', number: n, gear_ref: '', fed_by: [], asked: [], feeds: [],
    ends: [{ id: 9000 + n, provider: 'portaudio', key: `Booth interface#${n}`, gear: null, gear_ref: '', direction: 'source', number: n, gear_name: `Booth interface ${n}`, missing: false }] }));
  const PORT = [{ id: 'port:relay:1', key: 'mac:02:00:00:00:00:01/eth0', name: 'eth0', friendly_name: 'Ethernet', mac: '02:00:00:00:00:01', ipv4: ['192.0.2.10/24'],
    default_route: true, up: true, speed_mbps: 1000, kind: 'ethernet', virtual: false, vpn: false, loopback: false, link_local_only: false, index: null, present: true, known: true,
    note: '', relay_name: '', classes: [] }];
  const told_of = (x, key) => {
    if (typeof x === 'string') return elsewhere(x);
    if (Array.isArray(x)) {
      if (key === 'input_devices' || key === 'output_devices') return CARD;
      if (x.some(v => v && v.friendly_name !== undefined)) return PORT;
      if (key === 'channels' && x.some(v => v && v.providers)) return x.filter(v => !v.providers.includes('portaudio')).map(v => told_of(v)).concat(INPUTS);
      const out = x.map(v => told_of(v));
      if (!out.length || out.some(v => typeof v !== 'string') || String(out) === String(x)) return out;
      return key === 'hosts' || key === 'names' ? [...new Set(out)].sort() : [...new Set(out)];
    }
    if (!x || typeof x !== 'object') return x;
    const out = Object.fromEntries(Object.entries(x).map(([k, v]) => [k, told_of(v, k)]));
    return x.kind === 'relay' && x.ips ? { ...out, host: 'relay-computer', ips: ['192.0.2.10'] } : out;
  };
  const json = Response.prototype.json;
  Response.prototype.json = async function () { return told_of(await json.call(this)); };
  const heard = (es, e) => { if (e.type !== 'open' && e.type !== 'error' && silent.delete(es)) touch(); };
  const told = f => typeof f === 'function' ? function (e) { heard(this, e); if (!frozen) return f.call(this, e); } : f;
  for (const kind of [window.EventSource, window.WebSocket]) {
    const add = kind.prototype.addEventListener;
    kind.prototype.addEventListener = function (type, f, ...rest) { return add.call(this, type, told(f), ...rest); };
    for (const on of ['onmessage', 'onopen', 'onerror', 'onclose']) {
      const was = Object.getOwnPropertyDescriptor(kind.prototype, on);
      if (was) Object.defineProperty(kind.prototype, on, { ...was, set(f) { was.set.call(this, told(f)); } });
    }
  }
  // A caption stream that is open and has said the same three lines, in the shape Relay's own opens with. The real one is
  // tests/test_live_stream.py's business: its words come when they come.
  const SAID = __CAPTIONS__, Real = window.EventSource;
  class Said extends EventTarget {
    constructor(url) {
      super();
      const asked = new URL(url, location.href).searchParams, stream = asked.get('stream'), lang = (asked.get('lang') || 'ENGLISH').toUpperCase();
      const lines = (stream === 'transcription' ? SAID.ENGLISH : SAID[lang] || SAID.SPANISH).map((text, n) => ({ seq: n + 1, text, ts: 1796660000 + n }));
      this.url = url; this.readyState = 0;
      setTimeout(() => {
        if (this.readyState === 2) return;
        this.readyState = 1; this.tell(new Event('open'));
        this.tell(new MessageEvent('message', { data: JSON.stringify({ type: 'snapshot', stream, lang, open: '', ts: 1796660003, lines }) }));
      }, 0);
    }
    tell(e) { this['on' + e.type]?.(e); this.dispatchEvent(e); }
    close() { this.readyState = 2; }
  }
  // A stream tells a page what is on now as soon as it opens, so the page is not ready before that; one with nothing to say has 1.5 s.
  const silent = new Map();
  window.EventSource = function (url, how) {
    if (/[?&]stream=(transcription|translation)\b/.test(url)) return new Said(url);
    const es = new Real(url, how);
    silent.set(es, performance.now());
    return es;
  };
  const spoken = () => { for (const [es, at] of silent) if (es.readyState === 2 || performance.now() - at > 1500) silent.delete(es); return !silent.size; };
  Object.assign(window.EventSource, { CONNECTING: 0, OPEN: 1, CLOSED: 2 });
  const MONTH = '(?:Jan(?:uary)?|Feb(?:ruary)?|Mar(?:ch)?|Apr(?:il)?|May|June?|July?|Aug(?:ust)?|Sep(?:t(?:ember)?)?|Oct(?:ober)?|Nov(?:ember)?|Dec(?:ember)?)';
  const DAY = '(?:Mon|Tues?|Wed(?:nes)?|Thu(?:rs)?|Fri|Sat(?:ur)?|Sun)(?:day)?';
  const RULES = [
    [/(?:\/private)?\/(?:var\/folders|tmp)\/[^\s,;]*?relay-[^\s\/,;]*/g, '/srv/relay'],
    [/\/(?:Users|home)\/[^\s\/]+/g, '/home/relay'],
    [/\b\d+ connections?\b/g, '3 connections'],
    [/\b\d+ (packets|messages) heard\b/g, '64 $1 heard'],
    [/\b\d+(?:\.\d+)? ms\b/g, '3 ms'],
    [/\b(?:[0-9a-f]{4} ){7,}[0-9a-f]{4}\b/g, '0123 4567 89ab cdef 0123 4567 89ab cdef 0123 4567 89ab cdef 0123 4567 89ab cdef'],
    // Before the clock times, which look like parts of these.
    [/\b(?:[0-9A-Fa-f]{2}:){7,}[0-9A-Fa-f]{2}\b/g, 'AB:CD:EF:AB:CD:EF:AB:CD'],
    [/\bfe80:[0-9a-f:]+(?:%\w+)?/g, 'fe80::1'],
    [/\b\d{4}-\d\d-\d\d(?:[T ]\d\d:\d\d(?::\d\d)?(?:\.\d+)?Z?)?/g, '2026-01-04'],
    [new RegExp(`\\b${DAY},? ${MONTH} \\d{1,2}(?:,? \\d{4})?\\b`, 'g'), 'Sun, Jan 4'],
    [new RegExp(`\\b${MONTH} \\d{1,2}(?:,? \\d{4})?\\b`, 'g'), 'Jan 4'],
    [new RegExp(`\\b\\d{1,2} ${MONTH}(?: \\d{4})?\\b`, 'g'), '4 Jan'],
    [/\b\d{1,2}\/\d{1,2}\/\d{2,4}\b/g, '1/4/2026'],
    [/[-+\u2212]?(?<![\d.])\d{1,3}:\d\d(?::\d\d)?(?!\d)(?:\.\d+)?(?:\s?[AaPp]\.?[Mm]\b\.?)?/g, '10:00'],
    [/\b\d+(?:\.\d+)?\s?(?:ms|s|sec|secs|seconds?|m|min|mins|minutes?|h|hours?|d|days?)(?: \d+\s?(?:s|m|min|h))?(?= (?:ago|left|over|early|late|behind|ahead)\b)/g, '5 min'],
    [/\bjust now\b/g, '5 min ago'],
    [/\b[0-9a-f]{32,}\b/g, '0123456789abcdef0123456789abcdef'],
    [/\b\d+(?:\.\d+)? (?:[KMGT]i?B)\b/g, '10 MB'],
  ];
  const plain = s => { s = elsewhere(s); for (const [a, b] of RULES) s = s.replace(a, b); return s; };
  window.__still = {
    quiet: ms => waiting === 0 && spoken() && performance.now() > again && (!demo || steps === STEPS) && document.fonts.status === 'loaded' && performance.now() - last > ms,
    freeze() { frozen = true; },
    plain() {
      const walk = document.createTreeWalker(document.documentElement, NodeFilter.SHOW_TEXT);
      for (let n = walk.nextNode(); n; n = walk.nextNode()) {
        if (/^(SCRIPT|STYLE)$/.test(n.parentNode.nodeName)) continue;
        const now = plain(n.data); if (now !== n.data) n.data = now;
      }
      for (const f of document.querySelectorAll('input:not([type=file]), textarea')) {
        if (['checkbox', 'radio', 'range', 'number', 'color', 'date', 'time', 'datetime-local'].includes(f.type)) continue;
        const now = plain(f.value); if (now !== f.value) f.value = now;
      }
      document.activeElement?.blur?.();
    },
  };
})()"""


def still_script(own: list[str]) -> str:
    """STILL, told this computer's names and addresses (`own`, as Relay lists them) so that no picture carries them."""
    full = socket.gethostname()
    names = {n.lower().removesuffix(".local") for n in [full, full.split(".")[0], *own]}
    names = sorted((n for n in names if len(n) > 2 and n not in ("localhost", "127.0.0.1", "::1")), key=lambda n: (-len(n), n))
    return STILL.replace("__OWN__", json.dumps(names)).replace("__CAPTIONS__", json.dumps(CAPTIONS))


@dataclass
class Difference:
    pixels: int
    reason: str
    picture: Image.Image | None = None

    def __bool__(self) -> bool:
        return bool(self.reason)


def compare(expected: Image.Image, actual: Image.Image) -> Difference:
    """What differs, with a picture that keeps the page faint and paints the changed pixels red. Falsy when they match."""
    if expected.size != actual.size:
        return Difference(0, f"the size changed from {expected.size[0]}x{expected.size[1]} to {actual.size[0]}x{actual.size[1]}")
    red, green, blue = ImageChops.difference(expected.convert("RGB"), actual.convert("RGB")).split()
    changed = ImageChops.lighter(ImageChops.lighter(red, green), blue).point([0] * (FAINT + 1) + [255] * (255 - FAINT))
    pixels = changed.histogram()[255]
    if pixels < ENOUGH:
        return Difference(pixels, "")
    shown = Image.blend(actual.convert("L").convert("RGB"), Image.new("RGB", actual.size, "white"), 0.75)
    shown.paste((214, 30, 30), mask=changed)
    return Difference(pixels, f"{pixels} pixels changed", shown)


def save(picture: Image.Image, path: Path) -> None:
    """Lossless WebP: about half a PNG, and a browser opens it."""
    path.parent.mkdir(parents=True, exist_ok=True)
    picture.convert("RGB").save(path, "WEBP", lossless=True, quality=80, method=4)
