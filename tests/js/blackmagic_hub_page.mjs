// The Blackmagic admin page drawn from what a real Relay answered (DESK-16). `tests/test_blackmagic_hub_page.py` saves a
// preset on a connected Videohub, writes the answer of GET /api/admin/blackmagic to the file named in RELAY_HUB_ANSWER, and
// runs this; it is not one of the `*.test.mjs` files, which need no server.
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";
import vm from "node:vm";

const answer = JSON.parse(readFileSync(process.env.RELAY_HUB_ANSWER, "utf8"));
const script = (path) => readFileSync(new URL("../../app/" + path, import.meta.url), "utf8");

/** Just enough of an element for these two scripts. */
function node(tag) {
  let own = "";
  const el = {
    tagName: tag.toUpperCase(), nodeType: 1, children: [], dataset: {}, style: {}, attrs: {},
    className: "", hidden: false, disabled: false, value: "", checked: false, selected: false, open: false,
    id: "", type: "", title: "", htmlFor: "", maxLength: 0, placeholder: "", autocomplete: "", src: "", alt: "",
    onclick: null, onchange: null, oninput: null, ontoggle: null,
    setAttribute: (k, v) => { el.attrs[k] = String(v); },
    removeAttribute: (k) => { delete el.attrs[k]; },
    getAttribute: (k) => el.attrs[k] ?? null,
    addEventListener: () => {},
    append: (...kids) => { kids.forEach((c) => el.children.push(typeof c === "object" ? c : text(c))); },
    appendChild: (c) => { el.children.push(c); return c; },
    prepend: (...kids) => { el.children.unshift(...kids); },
    replaceChildren: (...kids) => { own = ""; el.children = []; el.append(...kids); },
    querySelector: () => null,
    querySelectorAll: () => [],
    contains: () => false,
    classList: { add: () => {}, remove: () => {}, toggle: () => {}, contains: () => false },
    getBoundingClientRect: () => ({ left: 0, top: 0, width: 0, height: 0 }),
  };
  Object.defineProperty(el, "textContent", {
    get: () => own + el.children.map((c) => c.textContent).join(""),
    set: (v) => { own = String(v); el.children = []; },
  });
  return el;
}
const text = (t) => { const n = node("#text"); n.textContent = t; return n; };

const ids = new Map();
const byId = (id) => { if (!ids.has(id)) ids.set(id, node("div")); return ids.get(id); };
const document = {
  hidden: false, activeElement: null, getElementById: byId, createElement: node, createElementNS: (_, t) => node(t),
  createTextNode: text, querySelector: () => null, querySelectorAll: () => [], addEventListener: () => {},
};
const page = { document, Node: Object, setInterval: () => 0, setTimeout: () => 0, clearTimeout: () => {}, addEventListener: () => {},
  location: { pathname: "/admin", search: "", hash: "" }, console };
page.window = page;
vm.createContext(page);
vm.runInContext(script("static/relay-ui.js"), page);

const failures = [];
const ui = page.relayUI;
ui.can = () => true;
ui.api = async () => answer;
ui.pill = (label) => text(label);
ui.routeEditor = () => ({ reload: () => {} });
page.RelayAdmin = { $: byId };
vm.runInContext(script("modules/blackmagic/static/bmdraw.js"), page);
process.on("unhandledRejection", (e) => failures.push(e));

// The page keeps what it shows when a redraw throws, which is how DESK-16 stayed quiet: here the error is kept too.
const quiet = "catch (e) { /* the page keeps what it shows */ }";
const source = script("modules/blackmagic/static/blackmagic.js");
assert.ok(source.includes(quiet), "the refresh still catches as this expects");
page.swallowed = (e) => failures.push(e);
vm.runInContext(source.replace(quiet, "catch (e) { window.swallowed(e); }"), page);
for (let i = 0; i < 200; i++) await Promise.resolve();

const drawer = byId("bmDrawer");
const all = (el) => [el, ...el.children.flatMap(all)];
const buttons = all(drawer).filter((e) => e.tagName === "BUTTON").map((e) => e.textContent);
const [hub] = answer.devices;
const [preset] = hub.presets;
assert.equal(failures.map((e) => e.stack).join("\n"), "", "the page drew without an error");
assert.ok(buttons.includes(preset.name), `the preset's button is drawn, among ${JSON.stringify(buttons)}`);
assert.ok(drawer.textContent.includes(`${preset.outputs} outputs`), "and how many outputs it sets");
assert.ok(preset.outputs > 0, "which the server counted");
const options = all(drawer).filter((e) => e.tagName === "OPTION").map((e) => e.textContent);
for (const input of hub.videohub.inputs) assert.ok(options.some((o) => o.endsWith(input.label)), `the router's input ${input.label} can be chosen`);
assert.ok(buttons.includes("Save preset") && buttons.includes("Delete"), "the page draws on to the end of the panel");
console.log("drawn");
