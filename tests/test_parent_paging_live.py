"""Parent paging (#220) over HTTP against the running servers (#663, #681): the settings and their cleaning, a room's link and what the room page
refuses, the permissions, and the module switched on and off.

The black-box half of tests/test_parent_paging.py, against the Rust module. Planning Center and ProPresenter are not reachable from a test, so what
needs them (the Check-Ins list, the page reaching ProPresenter) is covered by the crate's own tests (native/modules/parent_paging/tests).

Run: .venv/bin/python tests/test_parent_paging_live.py
"""
from __future__ import annotations

import hashlib
import ssl
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

A = "/api/admin/parent-paging"

with Live(config={"modules": {"parent_paging": {"enabled": True}}}) as relay:
    admin = relay.owner()
    viewer = relay.viewer()

    with section("the setup"):
        st = admin.get(A).json()
        eq("defaults", st["settings"], {"mode": "queue", "message": "Parent Page", "token": "code", "timeout_min": 10, "rooms": []})
        eq("Planning Center and ProPresenter are off, so it says what it needs", sorted(st["needs"]), ["Planning Center", "ProPresenter"])
        r = admin.put(A + "/settings", json={"mode": "auto", "message": "  Pick  up ", "timeout_min": 999, "rooms": [{"id": "x"}]})
        eq("saved and cleaned; rooms cannot be set here", (r.status_code, {k: r.json()["settings"][k] for k in ("mode", "message", "timeout_min", "rooms")}),
           (200, {"mode": "auto", "message": "Pick up", "timeout_min": 120, "rooms": []}))
        eq("a bad mode is the default one", admin.put(A + "/settings", json={"mode": "loud"}).json()["settings"]["mode"], "queue")
        eq("a body that is not an object is refused", admin.put(A + "/settings", json=[1]).status_code, 422)
        eq("Check-Ins rooms need Planning Center to be set up", (admin.get(A + "/locations").status_code,
                                                                  admin.get(A + "/locations").json()["error"]),
           (409, "Planning Center is not set up. Save its application ID and secret first."))

    with section("rooms and their links"):
        eq("a room needs a Check-Ins room", admin.post(A + "/rooms", json={"location_id": "x"}).status_code, 400)
        r = admin.post(A + "/rooms", json={"location_id": "301", "name": "  Room   3 ", "event": "Sunday Kids"})
        room = r.json()["room"]
        eq("a room is added, named tidily, with no secret shown", (room["name"], room["location_id"], "secret" in room, "secret" in str(admin.get(A).json())),
           ("Room 3", "301", False, False))
        link = admin.get(A + f"/rooms/{room['id']}/link").json()
        path = link["path"]
        check("the link is on the address the admin uses", link["url"] == admin.base_url.__str__().rstrip("/") + path or link["url"].endswith(path), link)
        eq("an unknown room has no link", admin.get(A + "/rooms/ffffffff/link").status_code, 404)

        page = admin.get(path)
        eq("the room page opens with the link, no sign-in needed", (page.status_code, "Room 3" in page.text), (200, True))
        eq("and is kept out of caches and search", (page.headers["cache-control"], page.headers["referrer-policy"], page.headers["x-robots-tag"]),
           ("no-store", "no-referrer", "noindex"))
        eq("a made-up link is not found", admin.get("/paging/" + "a" * 24).status_code, 404)
        eq("never through the remote access tunnel", admin.get(path, headers={"cf-ray": "1"}).status_code, 404)
        eq("never on the viewer port", viewer.get(path).status_code, 404)
        state = admin.get(path + "/state").json()
        eq("with Planning Center off, the room says so and lists nobody", (state["room"], state["kids"], state["note"]),
           ("Room 3", [], "Planning Center is not set up. Save its application ID and secret first."))
        eq("a child not on the list cannot be paged", admin.post(path + "/page", json={"kid": "1"}).status_code, 404)

        new = admin.post(A + f"/rooms/{room['id']}/new-link").json()
        eq("a new link works and the old one stops at once", (admin.get(new["path"]).status_code, admin.get(path).status_code), (200, 404))
        eq("a room is renamed", admin.put(A + f"/rooms/{room['id']}", json={"name": "Toddlers"}).json()["settings"]["rooms"][0]["name"], "Toddlers")
        eq("a room needs a name", admin.put(A + f"/rooms/{room['id']}", json={"name": " "}).status_code, 400)
        eq("a page that is not up cannot be shown or cleared", (admin.post(A + "/pages/zzzzzzzz/show").status_code,
                                                                 admin.post(A + "/pages/zzzzzzzz/clear").status_code), (404, 404))
        eq("clearing nothing is fine", admin.post(A + "/pages/clear").json()["pages"], [])
        eq("a room is removed with its link", (admin.delete(A + f"/rooms/{room['id']}").status_code, admin.get(new["path"]).status_code), (200, 404))

    with section("a room's panel (#313)"):
        pid, key = "0123456789abcdef" * 2, "b" * 32
        viewer.post("/api/panels/checkin", json={"id": pid, "name": "Nursery", "version": "0.8.0", "feeds": [{"stream": "paging"}]})
        rid = admin.post(A + "/rooms", json={"location_id": "302", "name": "Nursery"}).json()["room"]["id"]
        panel, ask = relay.anonymous(), {"panel": pid, "key": key}  # as the panel asks: no sign-in, no Origin
        eq("a panel that is not paired is told to pair, and nothing else", panel.post("/paging/_panel/state", json=ask).json(), {"state": "pair"})
        eq("never on the viewer port or through the tunnel", (viewer.post("/paging/_panel/state", json=ask).status_code,
                                                              panel.post("/paging/_panel/state", json=ask, headers={"cf-ray": "1"}).status_code), (404, 404))
        eq("a panel Relay has not heard of is not answered", panel.post("/paging/_panel/state", json={"panel": "f" * 32, "key": key}).status_code, 404)
        der = ssl.PEM_cert_to_DER_cert(Path(relay.home, "certs", "admin.crt").read_text())
        digits = hashlib.sha256(f"{hashlib.sha256(der).hexdigest()}:{key}".encode()).hexdigest()[:16].upper()
        code = " ".join(digits[i:i + 4] for i in range(0, 16, 4))
        eq("the code shown is made from the certificate the panel sees", [p["code"] for p in admin.get(A).json()["panels"]], [code])

        pair = A + f"/panels/{pid}/pair"
        eq("pairing is the setup's permission", (panel.post(pair, json={"room": rid, "code": code}).status_code,
                                                 relay.user("operator", "op2").post(pair, json={"room": rid, "code": code}).status_code,
                                                 viewer.post(pair, json={}).status_code), (401, 403, 404))
        eq("another code pairs nothing", admin.post(pair, json={"room": rid, "code": "0000 0000 0000 0000"}).status_code, 409)
        eq("the operator pairs it", admin.post(pair, json={"room": rid, "code": code}).status_code, 200)
        got = panel.post("/paging/_panel/state", json=ask).json()
        eq("then it reads its own room", (got["state"], got["room"], got["kids"]), ("ok", "Nursery", []))
        eq("another key is told to pair", panel.post("/paging/_panel/state", json={**ask, "key": "c" * 32}).json(), {"state": "pair"})
        eq("unpaired, it is refused", (admin.delete(A + f"/panels/{pid}").status_code,
                                       panel.post("/paging/_panel/page", json={**ask, "kid": "1"}).status_code), (200, 403))
        admin.delete(A + f"/rooms/{rid}")

    with section("permissions"):
        eq("the viewer port has no routes", viewer.get(A).status_code, 404)
        member = relay.user("member")
        eq("a member sees nothing", (member.get(A).status_code, member.put(A + "/settings", json={}).status_code), (403, 403))
        viewer_role = relay.user("viewer")
        eq("a viewer sees the pages up but cannot change anything", (viewer_role.get(A).status_code, viewer_role.put(A + "/settings", json={}).status_code,
                                                                    viewer_role.post(A + "/pages/clear").status_code), (200, 403, 403))
        operator = relay.user("operator")
        eq("an operator clears pages but cannot change the setup", (operator.post(A + "/pages/clear").status_code, operator.get(A + "/locations").status_code), (200, 403))

    with section("the audit trail"):
        actions = {e["action"] for e in admin.get("/api/admin/audit").json()["entries"]}
        check("changes are recorded", {"parent_paging.settings", "parent_paging.room_add", "parent_paging.room_link", "parent_paging.room_rename",
                                       "parent_paging.room_delete", "parent_paging.clear_all"} <= actions, actions)

    with section("switched off"):
        eq("the Owner switches it off", admin.post("/api/admin/modules/parent_paging", json={"enabled": False}).status_code, 200)
        relay.restart_server()  # the switch route is still the app's; the Rust server reads the saved switch when it starts
        admin = relay.owner()
        eq("off: the admin routes and the room pages are gone", (admin.get(A).status_code, admin.get(path).status_code), (404, 404))

done()
