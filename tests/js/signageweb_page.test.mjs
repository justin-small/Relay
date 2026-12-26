// The Web & YouTube page's list (#1222): the HTTP answer and the framing policy are two lines, and only a real success is green.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

class Node_ {
  constructor() { Object.assign(this, { childNodes: [], className: "", hidden: false, _text: "" }); }
  append(...nodes) { this.childNodes.push(...nodes); }
  appendChild(n) { this.childNodes.push(n); return n; }
  setAttribute() {}
  addEventListener() {}
  get textContent() { return this._text; }
  set textContent(v) { this._text = String(v); this.childNodes = []; }
}

// The lines under one saved link, as [style, words].
async function lines(link) {
  const byId = {};
  const $ = (id) => (byId[id] ||= new Node_());
  const win = {
    document: { getElementById: $, createElement: () => new Node_(), addEventListener() {} },
    RelayAdmin: { $, api: async () => ({ links: [{ id: "a", name: "Menu", kind: "web", url: "https://example.org/", ...link }] }) },
    relayUI: { can: () => false, api: async () => ({}), el: (tag, cls, text) => Object.assign(new Node_(), { className: cls, textContent: text }) },
  };
  win.window = win;
  vm.createContext(win);
  vm.runInContext(readFileSync(new URL("../../app/modules/signage_web/static/signageweb.js", import.meta.url), "utf8"), win);
  await new Promise(setImmediate);
  const [row] = byId.swList.childNodes;
  return row.childNodes[0].childNodes.slice(2).map((n) => [n.className.replace("note", "").trim(), n.textContent]);
}

const check = (state, http, frame) => ({ check: { state, note: "x", http: { state: http, note: "H." }, frame: { state: frame, note: "F." } } });

test("the answer and the framing are two lines, each in its own colour", async () => {
  for (const [state, http, frame, tones] of [
    ["ok", "ok", "ok", ["ok", "ok"]],
    ["error", "error", "ok", ["err", ""]],
    ["blocked", "ok", "blocked", ["ok", "err"]],
    ["unsure", "untested", "untested", ["", ""]],
    ["offline", "offline", "untested", ["warn", ""]],
  ]) {
    const got = await lines(check(state, http, frame));
    assert.deepEqual(got.map((l) => l[1]), ["Address: H.", "Framing: F."]);
    assert.deepEqual(got.map((l) => l[0]), tones, `${http} and ${frame}`);
  }
});

test("a check from an older Relay is one line, and a web page's ok is not green", async () => {
  const note = "The site answered with an error (503), but allows framing.";
  assert.deepEqual(await lines({ check: { state: "ok", note } }), [["", note]]);
  assert.deepEqual(await lines({ check: { state: "blocked", note: "No." } }), [["err", "No."]]);
  assert.deepEqual(await lines({ kind: "youtube", check: { state: "ok", note: "Yes." } }), [["ok", "Yes."]]);
  assert.deepEqual(await lines({}), [["", "Not checked yet."]]);
});
