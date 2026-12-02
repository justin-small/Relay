"""Signal map (#679) over HTTP against the running servers: the patch list saved, shown with Dante off, replaced and removed, the refusals, who may use the routes,
the audit trail and the module switched on and off.

The black-box half of tests/test_signalmap.py, against the Rust module. Reading a patch list and joining it with Dante's routing (every state, the switch port,
a desk's show-file patch) are the module's own Rust tests (`native/modules/signalmap/tests/`); here the routes are driven through the real server.

Run: .venv/bin/python tests/test_signalmap_live.py
"""
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

SM = "/api/admin/signalmap"

with Live(config={"modules": {"signalmap": {"enabled": True}}}) as relay:
    admin = relay.owner()
    operator = relay.user("operator")
    viewer = relay.user("viewer")
    member = relay.user("member")

    with section("empty to begin with"):
        r = admin.get(SM)
        eq("reads", r.status_code, 200)
        s = r.json()
        eq("nothing saved", (s["saved"], s["rows"], s["unpatched"]), (None, [], []))
        eq("Dante is not on", s["dante"], False)
        eq("the viewer port has no routes", relay.viewer().get(SM).status_code, 404)
        eq("a member may not look", member.get(SM).status_code, 403)
        eq("a viewer may", viewer.get(SM).status_code, 200)

    with section("saving a patch list"):
        eq("a viewer cannot (403)", viewer.put(SM + "/patch", json={"text": "1,Kick"}).status_code, 403)
        eq("an operator cannot (403)", operator.put(SM + "/patch", json={"text": "1,Kick"}).status_code, 403)
        r = admin.put(SM + "/patch", json={"text": ",,\n"})
        eq("a list with no names is refused", r.status_code, 400)
        check("and says why", r.json()["detail"].startswith("Relay found no rows with a name."), r.json())
        eq("text is required", admin.put(SM + "/patch", json={"text": 5}).json(), {"detail": "Send the patch list as text."})
        eq("so is JSON", admin.put(SM + "/patch", data="no", headers={"content-type": "application/json"}).status_code, 400)
        r = admin.put(SM + "/patch", json={"text": "1,Kick,A1\n2,Snare Top,A2\n3,Mains L"})
        eq("saved", r.status_code, 200)
        s = r.json()
        eq("shown without Dante", [x["live"]["state"] for x in s["rows"]], ["unknown"] * 3)
        eq("with the three rows", [x["name"] for x in s["rows"]], ["Kick", "Snare Top", "Mains L"])
        check("and who saved it", s["saved"]["by"] != "" and s["saved"]["at"].endswith("Z"), s["saved"])
        eq("a viewer reads it", viewer.get(SM).json()["saved"]["text"].splitlines()[0], "1,Kick,A1")
        eq("a second save replaces the first", [x["name"] for x in admin.put(SM + "/patch", json={"text": "7,Tom"}).json()["rows"]], ["Tom"])

    with section("importing a desk's patch"):
        eq("a member may not (403)", member.post(SM + "/import", json={"desk": "d1"}).status_code, 403)
        eq("a viewer may not (403)", viewer.post(SM + "/import", json={"desk": "d1"}).status_code, 403)
        eq("with no sound desk module there is nothing to import (404)", admin.post(SM + "/import", json={"desk": "d1"}).status_code, 404)

    with section("removing it"):
        eq("a viewer cannot (403)", viewer.delete(SM + "/patch").status_code, 403)
        eq("an admin removes it", admin.delete(SM + "/patch").json()["saved"], None)

    with section("the audit trail"):
        actions = [e["action"] for e in admin.get("/api/admin/audit").json()["entries"]]
        check("a save is recorded", "signalmap.save" in actions, actions)
        check("a removal is recorded", "signalmap.clear" in actions, actions)

    with section("switched off"):
        eq("the Owner switches it off", admin.post("/api/admin/modules/signalmap", json={"enabled": False}).status_code, 200)
        relay.restart_server()  # the switch route is still the app's; the Rust server reads the saved switch when it starts
        eq("it answers 404 when off", admin.get(SM).status_code, 404)

done()
