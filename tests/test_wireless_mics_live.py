"""Wireless mics (#677) over HTTP against the running servers: the receivers and manual gear saved, shown as cards, the refusals, who may use the routes, the
audit trail and the module switched on and off.

Shure's framing, a receiver against a fake receiver on loopback, the settings, the
warnings and the positions are the module's own Rust tests (`native/modules/wireless_mics/tests/`); here the routes are driven through the real server.
NO REAL SHURE RECEIVER WAS USED.

Run: .venv/bin/python tests/test_wireless_mics_live.py
"""
from __future__ import annotations

import socket
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

W = "/api/admin/wireless-mics"

with Live(config={"modules": {"wireless_mics": {"enabled": True}}, "wireless_mics": {}}) as relay:
    admin = relay.owner()
    operator = relay.user("operator")
    viewer = relay.user("viewer")
    member = relay.user("member")

    with section("empty to begin with"):
        r = admin.get(W)
        eq("reads", r.status_code, 200)
        eq("no cards, and the page says it is unproven", (r.json()["cards"], r.json()["unproven"]), ([], True))
        eq("the viewer port has no routes", relay.viewer().get(W).status_code, 404)
        eq("a member may not look", member.get(W).status_code, 403)
        eq("a viewer may", viewer.get(W).status_code, 200)

    with section("saving the receivers and manual gear"):
        body = {"receivers": [{"id": "a1", "name": "Stage", "host": "127.0.0.1", "port": 9}], "manual": [{"id": "m1", "name": "Choir pack", "kind": "iem"}]}
        eq("a viewer cannot (403)", viewer.put(W + "/settings", json=body).status_code, 403)
        eq("an operator cannot (403)", operator.put(W + "/settings", json=body).status_code, 403)
        r = admin.put(W + "/settings", json=body)
        eq("saved", r.status_code, 200)
        cards = {c["key"]: c for c in r.json()["cards"]}
        eq("four receiver channels and one manual pack", sorted(cards), ["a1:1", "a1:2", "a1:3", "a1:4", "manual:m1"])
        eq("the pack has no readings", (cards["manual:m1"]["kind"], cards["manual:m1"]["online"], cards["manual:m1"]["battery"]), ("iem", None, None))
        check("a receiver nobody answers for is offline", cards["a1:1"]["online"] is False and cards["a1:1"]["present"] is False, cards["a1:1"])
        eq("a receiver with no address is refused", admin.put(W + "/settings", json={"receivers": [{"id": "z", "host": ""}]}).status_code, 400)
        eq("a made-up position is refused", admin.put(W + "/settings", json={**body, "assign": {"manual:m1": {"position_ref": "position:pco:1/1"}}}).status_code, 400)
        eq("a body that is not an object is refused", admin.put(W + "/settings", json=[1]).status_code, 422)
        eq("a viewer reads what was saved", [r["id"] for r in viewer.get(W).json()["receivers"]], ["a1"])

    with section("the audit trail"):
        actions = [e["action"] for e in admin.get("/api/admin/audit").json()["entries"]]
        check("a change is recorded", "wireless_mics.settings" in actions, actions)

    with section("switched off"):
        eq("the Owner switches it off", admin.post("/api/admin/modules/wireless_mics", json={"enabled": False}).status_code, 200)
        eq("it answers 404 at once", admin.get(W).status_code, 404)

    with section("the switch starts and stops the module"):
        with socket.create_server(("127.0.0.1", 0)) as rack:  # a receiver that says nothing: what matters is who is connected
            rack.settimeout(5)
            eq("switched on again", admin.post("/api/admin/modules/wireless_mics", json={"enabled": True}).status_code, 200)
            body = {"receivers": [{"id": "a1", "name": "Stage", "host": "127.0.0.1", "port": rack.getsockname()[1]}]}
            eq("pointed at it", admin.put(W + "/settings", json=body).status_code, 200)
            link, _ = rack.accept()
            with link:
                link.settimeout(5)
                eq("switched off", admin.post("/api/admin/modules/wireless_mics", json={"enabled": False}).status_code, 200)
                while link.recv(4096):  # what it sent while on, then the end; a link left open times out
                    pass
                check("the receiver's connection is closed", True)

done()
