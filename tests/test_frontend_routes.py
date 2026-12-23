"""Every `/api/` path written in a page script, a template or the phone app is a route the server has, by that method; and
what the phone app asks for is reachable from outside the building (TEST-08).

The server is asked about each path with OPTIONS, which no route takes: its `Allow` header names the methods the path does
have, and an unknown path has none, whoever asks. Only what is written out is checked: a path handed to a helper as a
suffix, or built from a variable base, is not seen.

Run: .venv/bin/python tests/test_frontend_routes.py
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
METHOD = r"""['"](GET|POST|PUT|PATCH|DELETE)['"]"""
# What counts as a path to check: an API route, and the one route a phone calls outside `/api/` ("Got it", MOB-02).
PATH = re.compile(r"/api/|/crew/notification/(?=\$\{|\{)")
STRING = r"""'(?:[^'\\\n]|\\.)*'|"(?:[^"\\\n]|\\.)*"|`(?:[^`\\]|\\.)*`"""
# A variable part of a path that stands for one of a few words, not an id: every one of them is asked for.
# (`/api/admin/modules/{}/test` is added from the server's own module list.)
ONE_OF = {
    "/api/admin/{}": ["/api/admin/start", "/api/admin/stop"],  # captions-buildings.js run()
    "/api/admin/talkback/{}": ["/api/admin/talkback/start", "/api/admin/talkback/stop"],
    "/api/admin/talkback/lanes/{}/{}": [f"/api/admin/talkback/lanes/1/{w}" for w in ("start", "stop", "restart")],
    "/api/admin/talkback{}/pin": ["/api/admin/talkback/pin", "/api/admin/talkback/lanes/1/pin"],
    "/api/admin/blackmagic/hyperdeck/{}": [f"/api/admin/blackmagic/hyperdeck/{w}" for w in ("record", "stop", "play")],
}
# Phone app calls that do not go through the outside list, and why.
NOT_THROUGH_THE_LIST = {
    ("POST", "/intercom/api/phones"): "made only in the building; away, the intercom goes through the remote phone page's own sign-in",
    ("", "/intercom/remote/api/sign-in"): "asked of the outside address itself, not under /remote-app (data/remoteTalk.ts)",
}


def sources() -> list[Path]:
    found = [p for d in ("app/static", "app/templates", "app/modules") for p in (ROOT / d).rglob("*") if p.suffix in (".js", ".html")]
    found = [p for p in found if "vendor" not in p.parts and not p.name.endswith((".min.js", ".umd.js"))]
    return sorted(found) + sorted(p for p in (ROOT / "apps/mobile/src").rglob("*") if p.suffix in (".ts", ".tsx") and p.name != "demo.ts")


def uncomment(text: str) -> str:
    """Blank out comments, leaving strings (and their `//`) alone."""
    keep = re.compile(rf"({STRING})|/\*.*?\*/|<!--.*?-->|\{{#.*?#\}}|(?<![:\\])//[^\n]*", re.S)
    return keep.sub(lambda m: m.group(1) or " ", text)


def with_constants(text: str) -> str:
    """`const API = '/api/x'` written out at each use, so that `API + '/y'` and `${API}/y` are read as whole paths."""
    define = re.compile(r"\b(?:const|let|var)\s+(\w+)\s*=\s*(['\"`])((?:/[\w-]+)?/api/[^'\"`\n]*)\2\s*([;,])")
    for found in list(define.finditer(text)):
        name, value = found.group(1), found.group(3)
        text = text.replace(found.group(0), found.group(4))
        text = text.replace("${" + name + "}", value)
        text = re.sub(rf"(?<![\w.'\"`/-]){re.escape(name)}(?![\w'\"`-]|\s*:)", lambda _: f"'{value}'", text)
    return text


def rest_of(text: str, at: int) -> tuple[str, int]:
    """What `+ …` adds after the literal that ends at `at`: written parts as they are, anything else as `{}`."""
    added = ""
    while plus := re.compile(r"\s*\+\s*").match(text, at):
        at = plus.end()
        if literal := re.compile(STRING).match(text, at):
            added += literal.group(0)[1:-1]
            at = literal.end()
            continue
        depth = 0
        while at < len(text):
            c = text[at]
            if depth == 0 and c in "+,;)]}\n:?":
                break
            depth += (c in "([{") - (c in ")]}")
            at += 1
        added += "{}"
    return added, at


def tidy(path: str) -> str | None:
    path = re.sub(r"\$\{(?:[^{}]|\{[^{}]*\})*\}|\{\{.*?\}\}", "{}", path)
    path = re.sub(r"^\{\}(?=/)", "", path).split("?")[0].split("#")[0]
    path = re.sub(r"(?<!/)(?:\{\})+$", "", path)  # a query or suffix held in a variable
    if not path.startswith("/") or not PATH.search(path) or any(c in path for c in " <>*|\\"):
        return None
    return path


def through_helpers(text: str) -> list[tuple[str, str]]:
    """What a file asks of its own helper, `function post(path) { send('POST', '/api/x/' + path) }` then `post('cut')`."""
    define = re.compile(rf"function\s+(\w+)\(\s*path\b[^)]*\)\s*\{{[^}}]*?{METHOD}\s*,\s*((?:(?:{STRING})\s*\+\s*)+)path\b")
    out = []
    for helper in define.finditer(text):
        name, method, written_base = helper.groups()
        base = "".join(part[1:-1] for part in re.findall(STRING, written_base))
        for used in re.finditer(rf"(?<![\w.]){name}\(\s*({STRING})", text):
            added, _ = rest_of(text, used.end())
            if path := tidy(base + used.group(1)[1:-1] + added):
                out.append((method, path))
    return out


def calls(text: str) -> list[tuple[str, str]]:
    """Each written path with the method it is called by, "" when the call does not say."""
    text = with_constants(uncomment(text))
    out = through_helpers(text)
    skip_to = 0
    for literal in re.finditer(STRING, text):
        if literal.start() < skip_to or not PATH.search(literal.group(0)):
            continue
        added, end = rest_of(text, literal.end())
        skip_to = end
        if re.compile(rf"(?:\s*\+\s*(?:{STRING}))*\s*\+\s*path\b").match(text, literal.end()):
            continue  # a helper's base: what it is called with is read by `through_helpers`
        path = tidy(literal.group(0)[1:-1] + added)
        if path is None:
            continue
        before = re.search(METHOD + r"\s*,\s*$", text[max(0, literal.start() - 40):literal.start()])
        after = re.compile(rf"\s*,\s*(?:{METHOD}|\{{[^{{}}]*?\bmethod:\s*{METHOD})").match(text, end)
        out.append((before.group(1) if before else next((g for g in after.groups() if g), "") if after else "", path))
    return out


def rust_pairs(file: str, constant: str) -> list[tuple[str, str]]:
    text = (ROOT / file).read_text(encoding="utf-8")
    block = text[text.index(f"const {constant}:"):]
    block = block[:block.index("];")]
    return re.findall(r'\("([A-Z]+)",\s*"([^"]+)"\)', block)


def listed(routes: list[tuple[str, str]], method: str, path: str) -> bool:
    """As `outside::listed` reads the list: `*` stands for something under the prefix."""
    return any((not method or m == method) and (path.startswith(p[:-1]) and len(path) >= len(p) if p.endswith("*") else p == path)
               for m, p in routes)


with section("reading paths out of a script"):
    sample = """
        const API = '/api/admin/x';  // '/api/in/a/comment'
        api('POST', API + '/go'); api('DELETE', API + '/items/' + encodeURIComponent(id));
        request(`/crew/api/chat/block/${userId}`, "DELETE"); fetch('/api/s?lane=' + lane);
        relayUI.api('/api/plain'); api('/api/put', { method: 'PUT' });
    """
    eq("paths and methods", calls(sample), [("POST", "/api/admin/x/go"), ("DELETE", "/api/admin/x/items/{}"), ("DELETE", "/crew/api/chat/block/{}"),
                                            ("", "/api/s"), ("", "/api/plain"), ("PUT", "/api/put")])
    helper = "const B = '/api/h'; function post(path, body) { return send('POST', B + '/' + path, body); } post('cut'); post('deck/' + which);"
    eq("what a helper is called with", calls(helper), [("POST", "/api/h/cut"), ("POST", "/api/h/deck/{}")])

written: dict[tuple[str, str], set[str]] = {}
phone: set[tuple[str, str]] = set()
for file in sources():
    for method, path in calls(file.read_text(encoding="utf-8")):
        name = file.relative_to(ROOT).as_posix()
        written.setdefault((method, path), set()).add(name)
        if name.startswith("apps/mobile/"):
            phone.add((method, path))

skip_without_server()

# The modules that serve pages on a port of their own are on from the start, so that their ports are open to ask.
with Live(config={"modules": {m: {"enabled": True} for m in ("cameras", "crew", "signage")}}) as relay:
    asked = [relay.owner(), relay.viewer(), *(relay.client(relay.module_url(m)) for m in ("cameras", "signage"))]
    known: dict[str, set[str]] = {}

    def methods(path: str) -> set[str]:
        if path not in known:
            known[path] = set()
            for client in asked:
                allow = client.request("OPTIONS", path).headers.get("allow", "")
                known[path].update(m.strip() for m in allow.split(",") if m.strip())
        return known[path]

    def served(method: str, path: str) -> bool:
        return all(method in m if method else bool(m) for m in (methods(p.replace("{}", "1")) for p in ONE_OF.get(path, [path])))

    testable = [m["id"] for m in asked[0].get("/api/admin/modules").json()["modules"] if m["has_test"]]
    ONE_OF["/api/admin/modules/{}/test"] = [f"/api/admin/modules/{m}/test" for m in testable]

    with section("the server tells a route from none"):
        eq("a route names its methods", "POST" in methods("/api/admin/modules/x"), True)
        eq("an unknown path names none", methods("/api/admin/nothing-of-the-kind"), set())
        eq("and a method a route does not have is a miss", served("DELETE", "/api/admin/modules"), False)

    with section("every written path is served"):
        check("the scripts, templates and phone app were read", len(written) > 200 and len(phone) > 30, (len(written), len(phone)))
        missing = [f"{m or 'ANY'} {p}  ({', '.join(sorted(files))})" for (m, p), files in sorted(written.items()) if not served(m, p)]
        check(f"all {len(written)} have a route", not missing, "\n" + "\n".join(missing))

with section("the phone's calls work away from the building"):
    crew = rust_pairs("native/modules/crew/src/lib.rs", "OUTSIDE")
    account = rust_pairs("native/relay-server/src/outside.rs", "ACCOUNT")
    check("both lists were read", len(crew) > 20 and len(account) >= 3, (len(crew), len(account)))
    outside = crew + account + [("GET", "/api/admin/me/outside")]  # `ADDRESS`, a constant in the list
    away = sorted((m, p) for m, p in phone if (m, p) not in NOT_THROUGH_THE_LIST and not listed(outside, m, p.replace("{}", "1")))
    check("every path is on the outside list", not away, "\n" + "\n".join(f"{m or 'ANY'} {p}" for m, p in away))
    check("every exception is still called", all(k in phone for k in NOT_THROUGH_THE_LIST), NOT_THROUGH_THE_LIST)

done()
