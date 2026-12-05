"""The app behind the Rust server (app/front.py, #653): its two calls with the server, and the port the server forwards.

In this process, with no Rust and no sockets: tests/test_rust_listeners.py runs the real programs together. Offline.
Run: .venv/bin/python tests/test_front.py
"""
import os
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
TMP = tempfile.mkdtemp()
os.environ["RELAY_CONFIG"] = os.path.join(TMP, "config.json")
os.environ["RELAY_ANNOUNCE"] = "0"
os.environ.pop("RELAY_DB_BACKUPS", None)
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _db  # noqa: E402

_db.start()
_db.reset()

from fastapi.testclient import TestClient  # noqa: E402

from app import front, serving, tls  # noqa: E402
from app.main import app  # noqa: E402

from _harness import check, done, eq, section  # noqa: E402

TOKEN = "front-token"
HEAD = {"X-Relay-Front": TOKEN}
REPORT = {
    "viewer_port": 8081, "admin_port": 8444, "notices": ["The viewer pages could not use port 80."],
    "groups": [
        {"key": "viewers", "label": "viewer pages", "traffic": "viewers", "configured": "0.0.0.0", "port": 8081, "secure": False,
         "hosts": ["0.0.0.0"], "notes": [], "prefixes": []},
        {"key": "panel", "label": "operator panel", "traffic": "crew", "configured": "0.0.0.0", "port": 8444, "secure": True,
         "hosts": ["10.0.0.5", "127.0.0.1"], "notes": ["Only on 10.0.0.5."], "prefixes": []},
        {"key": "signage.screens", "label": "Signage (screens)", "traffic": "viewers", "configured": "0.0.0.0", "port": 8091,
         "secure": False, "hosts": ["0.0.0.0"], "notes": [], "prefixes": ["/signage"]},
    ],
    "certificate": {"fingerprint": "AA:BB", "names": ["localhost", "127.0.0.1"], "expires": "2027-12-25T00:00:00Z",
                    "changed": {"from": "11:22", "to": "AA:BB", "at": "2026-11-23T00:00:00Z"}},
}


def scope(client="127.0.0.1", port=b"8081", typ="http"):
    headers = [(b"host", b"relay")] + ([(front.PORT_HEADER, port)] if port is not None else [])
    return {"type": typ, "client": (client, 5000), "server": ("127.0.0.1", 18080), "headers": headers}


with section("without a front token there is no front door"):
    os.environ.pop("RELAY_FRONT_TOKEN", None)
    eq("not enabled", front.enabled(), False)
    s = scope()
    front.adopt_port(s)
    eq("the port header is not believed", s["server"], ("127.0.0.1", 18080))
    client = TestClient(app, client=("127.0.0.1", 5000))
    eq("the plan is a 404", client.get("/api/internal/front", headers=HEAD).status_code, 404)
    eq("so is a report", client.post("/api/internal/front", headers=HEAD, json=REPORT).status_code, 404)

os.environ["RELAY_FRONT_TOKEN"] = TOKEN

with section("the port the client reached is put back in the scope"):
    eq("enabled", front.enabled(), True)
    s = scope()
    front.adopt_port(s)
    eq("from a loopback peer", s["server"], ("127.0.0.1", 8081))
    s = scope(typ="websocket", port=b"443")
    front.adopt_port(s)
    eq("a websocket too", s["server"], ("127.0.0.1", 443))
    for label, s in (("a peer on the LAN", scope(client="192.168.1.9")), ("a header that is not a number", scope(port=b"abc")),
                     ("a port out of range", scope(port=b"70000")), ("no header", scope(port=None)),
                     ("a lifespan scope", scope(typ="lifespan"))):
        front.adopt_port(s)
        eq(f"{label} changes nothing", s["server"], ("127.0.0.1", 18080))

with section("the server's calls need the token"):
    client = TestClient(app, client=("127.0.0.1", 5000))
    for label, headers in (("none", {}), ("a wrong one", {"X-Relay-Front": "guess"}), ("one of another length", {"X-Relay-Front": "x"})):
        eq(f"{label}: the plan", client.get("/api/internal/front", headers=headers).status_code, 404)
        eq(f"{label}: a report", client.post("/api/internal/front", headers=headers, json=REPORT).status_code, 404)
    plan = client.get("/api/internal/front", headers=HEAD)
    eq("the right one gets the plan", plan.status_code, 200)
    body = plan.json()
    check("with the module listeners and the reserved prefixes", {"listeners", "listener_prefixes", "panel_prefixes", "published"} <= set(body), body)
    eq("nothing is published until the server reports", body["published"]["viewer_port"], None)

with section("the module listeners are what the registry says"):
    from app.modules import modules

    on = [(m.manifest.id, lst.name, port) for m, lst, port in modules.listeners({})]
    eq("one entry for each listener of a module that is on", [(x["key"], x["port"]) for x in front.plan()["listeners"]],
       [(f"{m}.{n}", p) for m, n, p in on])
    for x in front.plan()["listeners"]:
        check(f"{x['key']} carries its class and a policy", x["traffic"] and x["policy"] in ("strict", "fallback"), x)
    want = [(p.id, p.min_role) for m in modules.all() for p in m.permissions]
    eq("the permissions of every module, on or off, so the server's role table knows them (#719)",
       [(x["id"], x["min_role"]) for x in front.plan()["permissions"]], want)
    eq("every prefix a module reserves", front.plan()["listener_prefixes"], list(modules.listener_prefixes()))

with section("the admin pages of the modules that are on are listed for the server (#719)"):
    from app.modules import modules

    anon = client.get("/api/internal/front/admin", headers={"host": "relay"})
    eq("without the token it is a 404", anon.status_code, 404)
    got = client.get("/api/internal/front/admin", headers=HEAD)
    eq("the right token gets the list", got.status_code, 200)
    listing = got.json()
    eq("one entry for each module that is on", [m["id"] for m in listing], [m.manifest.id for m in modules.active()])
    for m in listing:
        mod = modules.get(m["id"])
        eq(f"{m['id']}: its scripts and styles", (m["scripts"], m["styles"]), (list(mod.admin_scripts), list(mod.admin_styles)))
        eq(f"{m['id']}: each page carries the permission that shows it",
           [(p["id"], p["permission"], p["tab_of"]) for p in m["pages"]],
           [(p.id, p.permission or f"{m['id']}.view", p.tab_of) for p in mod.admin_pages])
    eq("a module with a sidebar page is in admin_nav, which is this list cut down to one user",
       sorted(e["id"] for e in modules.admin_nav()),
       sorted(m["id"] for m in listing if any(not p["tab_of"] for p in m["pages"])))

with section("what the server bound is published as run.py publishes it"):
    ok = client.post("/api/internal/front", headers=HEAD, json=REPORT)
    eq("accepted", (ok.status_code, ok.json()), (200, {"ok": True}))
    eq("the ports", (serving.viewer_port(0), serving.admin_port(0)), (8081, 8444))
    eq("the module's port answers only its prefix", serving.listener_prefixes(8091), ("/signage",))
    eq("and the viewer port is not a module's", serving.listener_prefixes(8081), None)
    eq("a module's bound port", serving.listener_bound(("/signage",)), 8091)
    notices = serving.notices()
    check("the notices: the server's and each listener's", "The viewer pages could not use port 80." in notices and "Only on 10.0.0.5." in notices, notices)
    eq("the Network page can say where the panel listens", [g.hosts for g in serving.groups() if g.key == "panel"], [["10.0.0.5", "127.0.0.1"]])
    d = tls.panel.describe()
    eq("the fingerprint", d["fingerprint"], "AA:BB")
    eq("the names", d["names"], ["localhost", "127.0.0.1"])
    eq("a replaced certificate is shown as changed", (d["changed"] or {}).get("to"), "AA:BB")
    eq("the plan now says what was published", client.get("/api/internal/front", headers=HEAD).json()["published"],
       {"viewer_port": 8081, "admin_port": 8444, "fingerprint": "AA:BB"})
    eq("a report that is not understood is refused", client.post("/api/internal/front", headers=HEAD, json={"nope": 1}).status_code, 400)
    eq("and one that is not JSON", client.post("/api/internal/front", headers=HEAD, content=b"{").status_code, 400)

with section("the app's own port rules follow the port the server forwarded"):
    local = TestClient(app, client=("127.0.0.1", 5000))
    eq("an admin path forwarded from the viewer port is refused", local.get("/admin", headers={"X-Relay-Port": "8081"}).status_code, 404)
    check("from the panel port it is not", local.get("/admin", headers={"X-Relay-Port": "8444"}, follow_redirects=False).status_code != 404)
    eq("a module's prefix is refused on the viewer port", local.get("/signage/x", headers={"X-Relay-Port": "8081"}).status_code, 404)
    lan = TestClient(app, client=("192.168.1.9", 5000))
    check("a client that is not the server cannot make itself the viewer port",
          lan.get("/admin", headers={"X-Relay-Port": "8081"}, follow_redirects=False).status_code != 404)

with section("what the Rust server asks of the modules for the live captions (#659)"):
    outside = client.get("/api/internal/captions/outside", headers=HEAD)
    eq("the app answers", outside.status_code, 200)
    got = outside.json()
    eq("with what the pages show", sorted(got), ["module_health", "module_status", "pills", "streams"])
    eq("the pills are a list, each module's health a table", (type(got["pills"]), type(got["module_health"])), (list, dict))
    eq("it needs the front token", client.get("/api/internal/captions/outside").status_code, 404)
    heard = []
    from app import modules as follow  # noqa: E402
    follow.listen("stream.started", lambda: heard.append("started"))
    follow.listen("stream.stopped", lambda: heard.append("stopped"))
    eq("a start is passed to the modules that follow it",
       client.post("/api/internal/stream/announce", headers=HEAD, json={"event": "stream.started"}).status_code, 200)
    eq("so is a stop", client.post("/api/internal/stream/announce", headers=HEAD, json={"event": "stream.stopped"}).status_code, 200)
    eq("they heard both", heard, ["started", "stopped"])
    eq("no other event is announced for the server", client.post("/api/internal/stream/announce", headers=HEAD, json={"event": "x"}).status_code, 400)
    eq("and it needs the token", client.post("/api/internal/stream/announce", json={"event": "stream.started"}).status_code, 404)

with section("what the Rust server asks of the app when it saves the settings (#724)"):
    redacted = client.get("/api/internal/config/redacted", headers=HEAD)
    eq("the app answers with the config an admin browser may see", redacted.status_code, 200)
    check("no key or token in it", not ({"openai_api_key", "vercel_api_key", "admin_token", "backup_key"} & set(redacted.json())))
    check("only whether each is set", {"openai_api_key_set", "backup_passphrase_set"} <= set(redacted.json()))
    eq("it needs the front token", client.get("/api/internal/config/redacted").status_code, 404)
    eq("the schedule is the server's now: the app has no door to poke it by", client.post("/api/internal/scheduler/poke", headers=HEAD).status_code, 404)

with section("what the Rust server asks of the app for the Schedules page (#723)"):
    got = client.post("/api/internal/schedules/used", headers=HEAD, json={"ref": "schedule:relay:nothing"})
    eq("a schedule nothing picks has no users", (got.status_code, got.json()), (200, []))
    eq("a ref that is not one has none either", client.post("/api/internal/schedules/used", headers=HEAD, json={"ref": "x"}).json(), [])
    eq("it needs the front token", client.post("/api/internal/schedules/used", json={"ref": "schedule:relay:a"}).status_code, 404)

with section("the server asks which modules apply routes and rename gear (found by tools/stress.py --rust, #725)"):
    got = client.get("/api/internal/routes/providers", headers=HEAD)
    eq("the providers are answered, not a server error", got.status_code, 200)
    eq("as the providers and the gear that can be renamed", sorted(got.json()), ["gear", "providers"])
    eq("they need the front token", client.get("/api/internal/routes/providers").status_code, 404)
    renamed = client.post("/api/internal/gear/rename", headers=HEAD, json={"provider": "nothing", "key": "k", "name": "n"})
    eq("a rename for a provider that is not there is declined, not a server error", (renamed.status_code, renamed.json()), (200, {"ok": False}))

with section("behind the server no module starts here, so no cue or push is sent twice (#665)"):
    import asyncio

    from app.modules import modules

    asyncio.run(modules.set_enabled("lighting", True))
    eq("the switch is saved for the server to read", modules.enabled("lighting"), True)
    eq("but the app's own copy is not running", modules.running("lighting"), False)
    asyncio.run(modules.start_enabled())
    eq("nor does a start-up start any", [m.manifest.id for m in modules.all() if modules.running(m.manifest.id)], [])
    asyncio.run(modules.set_enabled("lighting", False))

serving.reset()
done()
