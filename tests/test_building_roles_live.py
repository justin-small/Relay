"""Roles per building over HTTP against the running server (#1024): a building role only adds, it works for that
building's equipment alone, a route that was not taught about buildings takes the church-wide role only, API keys follow
their owner, and every change is in the audit log.

Run:.venv/bin/python tests/test_building_roles_live.py
"""
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

# Nothing listens at these addresses: a route that gets past the permission check says the device is not connected.
DEVICES = [{"id": i, "name": i, "kind": "videohub", "host": "127.0.0.1", "port": 9, "enabled": True}
           for i in ("aaaa1111", "bbbb2222")]
PAGES = [{"id": f"p{c}", "name": c, "cols": 2, "rows": 1, "cues": [{"id": c, "name": c}]} for c in ("a", "b")]
CONFIG = {"modules": {"blackmagic": {"enabled": True}, "lighting": {"enabled": True}},
          "blackmagic": {"devices": DEVICES}, "lighting": {"pages": PAGES}}

with Live(config=CONFIG) as relay:
    owner = relay.owner()
    viewer, admin = relay.user("viewer"), relay.user("admin")

    def person(name):
        return next(u for u in owner.get("/api/admin/users").json()["users"] if u["username"] == name)

    def may(client, path, body=None):
        """Whether the permission check lets this request through, whatever the route then says."""
        r = client.post(path, json=body or {})
        check(f"{path} answers", r.status_code < 500 or r.status_code in (502, 503), r.text[:200])
        return r.status_code not in (401, 403)

    with section("one building shows no buildings"):
        eq("me", viewer.get("/api/admin/me").json()["buildings"], [])
        eq("users", owner.get("/api/admin/users").json()["buildings"], [])

    main = owner.get("/api/admin/buildings").json()["buildings"][0]["ref"]
    youth = owner.post("/api/admin/buildings", json={"name": "Youth Hall"}).json()["buildings"][1]["ref"]
    for device, building in (("aaaa1111", main), ("bbbb2222", youth)):
        r = owner.put("/api/admin/buildings/equipment",
                      json={"module": "blackmagic", "list": "devices", "id": device, "building": building})
        eq(f"{device} is assigned", r.status_code, 200)
    roles_path = f"/api/admin/users/{person('viewer')['id']}/buildings"
    route = "/api/admin/blackmagic/videohub/route"

    def routes(client, device):
        return may(client, route, {"device": device, "output": 1, "input": 1})

    with section("before a building role"):
        eq("no captions", may(viewer, f"/api/admin/stop?building={youth}"), False)
        eq("no routing", routes(viewer, "bbbb2222"), False)
        eq("the church-wide role works everywhere",
           [may(admin, f"/api/admin/stop?building={b}") for b in (main, youth)] + [routes(admin, "aaaa1111")],
           [True, True, True])

    with section("giving a role in one building"):
        eq("a viewer cannot", viewer.put(roles_path, json={"roles": {youth: "admin"}}).status_code, 403)
        eq("not an owner role", owner.put(roles_path, json={"roles": {youth: "owner"}}).status_code, 400)
        eq("not a building that is not one", owner.put(roles_path, json={"roles": {"building:relay:gym": "operator"}}).status_code, 404)
        eq("operator in Youth Hall", owner.put(roles_path, json={"roles": {youth: "operator"}}).status_code, 200)
        eq("the Users list says so", person("viewer")["building_roles"], {youth: "operator"})
        eq("the church-wide role stays", person("viewer")["role"], "viewer")
        mine = viewer.get("/api/admin/me").json()["buildings"]
        eq("the person's buildings", [(b["name"], b["role"]) for b in mine], [("Main building", "viewer"), ("Youth Hall", "operator")])

    with section("what the building role opens"):
        eq("captions there", may(viewer, f"/api/admin/stop?building={youth}"), True)
        eq("…not in the other building", may(viewer, f"/api/admin/stop?building={main}"), False)
        eq("…nor with no building named", may(viewer, "/api/admin/stop"), False)
        eq("equipment there", routes(viewer, "bbbb2222"), True)
        eq("…not the other building's", routes(viewer, "aaaa1111"), False)
        eq("…nor a device that is not there", routes(viewer, "cccc3333"), False)

    with section("a board button, in that building only"):
        for page, building in (("pa", youth), ("pb", main)):
            eq(f"{page} is assigned", owner.put("/api/admin/buildings/equipment", json={
                "module": "lighting", "list": "pages", "id": page, "building": building}).status_code, 200)
        eq("a board", owner.post("/api/admin/boards", json={"name": "Cues"}).status_code, 200)
        items = [{"id": c, "type": "lighting.cue", "x": x, "y": 0, "w": 2, "h": 1, "props": {"cue": c}}
                 for x, c in ((0, "a"), (2, "b"))]
        eq("with a button each", owner.put("/api/admin/boards/cues", json={"pages": [{"id": "p1", "items": items}]}).status_code, 200)
        eq("pressed there", may(viewer, "/board/cues/_/press/a"), True)
        eq("…not the other building's", may(viewer, "/board/cues/_/press/b"), False)

    with section("church-wide areas and routes not taught about buildings"):
        eq("admin in Youth Hall", owner.put(roles_path, json={"roles": {youth: "admin"}}).status_code, 200)
        eq("no users", viewer.get("/api/admin/users").status_code, 403)
        eq("no buildings", may(viewer, "/api/admin/buildings", {"name": "Mine"}), False)
        eq("no places, even in that building", may(viewer, "/api/admin/places", {"name": "Stage"}), False)

    with section("an API key follows its owner"):
        # Only an Admin or above holds API keys, so a key never has less than its owner's church-wide role asks for.
        key_owner = relay.user("admin", username="keys")
        keys = person("keys")["id"]
        owner.put(f"/api/admin/users/{keys}/buildings", json={"roles": {youth: "admin"}})

        def key(permissions):
            made = key_owner.post("/api/admin/me/tokens", json={"name": "script", "permissions": permissions}).json()
            return relay.client(headers={"Authorization": "Bearer " + made["secret"]})

        eq("a key runs what its owner can", may(key(None), f"/api/admin/stop?building={youth}"), True)
        eq("…and a narrowed key is narrow in every building", may(key(["session.view"]), f"/api/admin/stop?building={youth}"), False)
        narrowed = key(None)
        owner.put(f"/api/admin/users/{keys}", json={"role": "viewer"})
        eq("a building role keeps no key alive below Admin", may(narrowed, f"/api/admin/stop?building={youth}"), False)

    with section("taking it away, and the audit log"):
        eq("cleared", owner.put(roles_path, json={"roles": {}}).status_code, 200)
        eq("no more captions there", may(viewer, f"/api/admin/stop?building={youth}"), False)
        log = owner.get("/api/admin/audit").text
        check("each change is recorded", log.count("user.building_roles") >= 3, log[:300])
        check("in plain words", "Operator in Youth Hall" in log, log[:300])

done()
