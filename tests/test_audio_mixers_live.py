"""Audio Mixers (#676) over HTTP against the running servers: the admin routes, their refusals and who may use them, the settings kept, the audit trail and
the module switched on and off.

The desks' protocols (Allen & Heath, SQ, X32/M32, WING, Yamaha), the watchdog,
the mirror and the show-file reader are the module's own Rust tests (`native/modules/audio_mixers/tests/`), which drive real sockets; here the routes are
driven through the real server, with a desk that nothing answers.

Run: .venv/bin/python tests/test_audio_mixers_live.py
"""
from __future__ import annotations

import socket
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

AM = "/api/admin/audio_mixers"

with socket.socket() as desk, Live(config={"modules": {"audio_mixers": {"enabled": True}}}) as relay:
    admin = relay.owner()
    operator = relay.user("operator")
    member = relay.user("member")

    with section("the page's state"):
        r = admin.get(AM)
        eq("reads", r.status_code, 200)
        state = r.json()
        eq("no desks yet", state["settings"]["desks"], [])
        check("the models to pick from are listed", {"avantis", "sq5", "x32", "wing", "cl5"} <= {m["id"] for m in state["models"]}, [m["id"] for m in state["models"]])
        check("and the colours", len(state["colours"]) > 0, state["colours"])
        eq("the viewer port has no routes", relay.viewer().get(AM).status_code, 404)
        eq("a member may not look", member.get(AM).status_code, 403)
        eq("an operator may", operator.get(AM).status_code, 200)

    with section("settings"):
        eq("an operator may not change them", operator.put(AM + "/settings", json={"names": {"on": True}}).status_code, 403)
        eq("a body that is not an object is a 422", admin.put(AM + "/settings", json=[1]).status_code, 422)
        eq("nothing to save", admin.put(AM + "/settings", json={"junk": 1}).json(), {"error": "Nothing to save."})
        eq("a desk needs a model", admin.put(AM + "/settings", json={"desks": [{"name": "FOH"}]}).json(), {"error": "Pick the desk's model."})
        r = admin.put(AM + "/settings", json={"desks": [{"model": "avantis", "name": "FOH", "host": "not an address!"}]})
        eq("an address that is not one", (r.status_code, r.json()["error"]), (400, "That is not an address: use the desk's IP address, like 192.168.1.70."))
        # Reserve a port without listening. The default port may belong to a running Avantis.
        desk.bind(("127.0.0.1", 0))
        r = admin.put(AM + "/settings", json={"desks": [{"model": "avantis", "name": "FOH", "host": "127.0.0.1", "port": desk.getsockname()[1]}]})
        eq("a desk is saved", r.status_code, 200)
        desks = r.json()["settings"]["desks"]
        eq("with an id of its own", (len(desks), bool(desks[0]["id"]), desks[0]["name"]), (1, True, "FOH"))
        eq("and kept", admin.get(AM).json()["settings"]["desks"][0]["id"], desks[0]["id"])
        did = desks[0]["id"]
        check("an operator sees the desks but not the watchdog", "watchdog" not in operator.get(AM).json()["settings"], operator.get(AM).json()["settings"])

    with section("moving a desk"):
        eq("a member may not", member.post(f"{AM}/{did}/control", json={"action": "mute", "strip": "ch1", "value": True}).status_code, 403)
        eq("an action that does nothing", operator.post(f"{AM}/{did}/control", json={"action": "dance"}).json(), {"error": "That does nothing."})
        eq("a desk that is not there", operator.post(f"{AM}/nope/control", json={"action": "mute", "strip": "ch1", "value": True}).status_code, 404)
        r = operator.post(f"{AM}/{did}/control", json={"action": "mute", "strip": "ch1", "value": True})
        eq("a desk nothing answers cannot be moved", r.status_code, 409)
        eq("saving a baseline needs a connected desk", admin.post(f"{AM}/{did}/baseline").status_code, 409)
        eq("and an operator may not", operator.post(f"{AM}/{did}/baseline").status_code, 403)
        eq("the names need ticking", operator.post(AM + "/names", json={"rows": []}).json(), {"error": "Tick the names to send."})
        eq("and confirming", operator.post(AM + "/names", json={"rows": [{"strip": "ch1", "name": "x"}]}).json(), {"error": "Confirm before sending names to the desk."})
        eq("a patch is not read yet", admin.get(f"{AM}/{did}/patch").status_code, 200)
        eq("a member may not look at it", member.get(f"{AM}/{did}/patch").status_code, 403)

    with section("people"):
        eq("an admin lists them", admin.get(AM + "/people").status_code, 200)
        check("with names", all("name" in p for p in admin.get(AM + "/people").json()["people"]), admin.get(AM + "/people").json())
        eq("an operator may not", operator.get(AM + "/people").status_code, 403)

    with section("the audit trail"):
        actions = [e["action"] for e in admin.get("/api/admin/audit").json()["entries"]]
        check("the setup is recorded", "audio_mixers.settings" in actions, actions)
        check("a refused move is not", "audio_mixers.mute" not in actions, actions)

    with section("switched off"):
        eq("the Owner switches it off", admin.post("/api/admin/modules/audio_mixers", json={"enabled": False}).status_code, 200)
        eq("it answers 404 at once", admin.get(AM).status_code, 404)
        eq("the Owner switches it on again", admin.post("/api/admin/modules/audio_mixers", json={"enabled": True}).status_code, 200)
        eq("it answers at once, with the desk kept", [d["name"] for d in admin.get(AM).json()["settings"]["desks"]], ["FOH"])

done()
