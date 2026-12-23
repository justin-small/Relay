"""The phone app from outside the building: /remote-app on the viewer port, which the tunnel points at."""
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import PASSWORD, Live, skip_without_server  # noqa: E402

skip_without_server()

NO = "That username or password did not work."


def sign_in(phone, username: str, password: str = PASSWORD):
    return phone.post("/remote-app/admin/login", data={"username": username, "password": password})


def setting(owner, value: str) -> None:
    saved = owner.post("/api/admin/crew", json={"name": "Crew", "show_plan": True, "geofence": None, "remote_app": value})
    eq(f"the setting is saved as {value}", (saved.status_code, saved.json().get("remote_app")), (200, value))


with Live(config={"modules": {"crew": {"enabled": True}}}) as relay:
    owner = relay.owner()
    relay.user("viewer")
    relay.user("operator")

    section("off until an operator switches it on")
    phone = relay.viewer()
    reply = sign_in(phone, "owner")
    eq("even the Owner cannot sign in from outside", (reply.status_code, reply.json()["detail"]), (401, NO))
    check("…and gets no session", "relay_admin" not in reply.headers.get("set-cookie", ""))
    eq("there is nothing to read", phone.get("/remote-app/api/admin/me").status_code, 401)
    inside = owner.get("/api/admin/me/outside")
    eq("the panel gives no outside address", (inside.status_code, inside.json()["url"]), (200, ""))
    key = inside.json()["key"]
    check("…and the pin of its public key, which phones keep", len(key) == 64 and set(key) <= set("0123456789abcdef"), key)

    section("operators only")
    setting(owner, "operators")
    eq("a viewer is refused like a wrong password", sign_in(relay.viewer(), "viewer").json().get("detail"), NO)
    eq("a wrong password is refused", sign_in(relay.viewer(), "operator", "nope nope nope").status_code, 401)
    operator = relay.viewer()
    eq("an operator signs in", sign_in(operator, "operator").status_code, 303)
    me = operator.get("/remote-app/api/admin/me")
    eq("…and is known", (me.status_code, me.json()["user"]["username"]), (200, "operator"))

    section("everyone on the crew")
    setting(owner, "everyone")
    viewer = relay.viewer()
    eq("a viewer signs in", sign_in(viewer, "viewer").status_code, 303)
    eq("the crew's day", viewer.get("/remote-app/crew/api/today").status_code, 200)
    eq("no tunnel, so no outside address", viewer.get("/remote-app/api/admin/me/outside").json()["url"], "")

    section("a notification is confirmed from outside (MOB-02)")
    ids = {u["username"]: u["id"] for u in owner.get("/api/admin/users").json()["users"]}
    sent = owner.post("/api/admin/crew/notifications", json={"message": "Come to the stage", "users": [ids["viewer"]]})
    eq("a notification is sent", sent.status_code, 200)
    waiting = viewer.get("/remote-app/crew/api/notifications").json()["notifications"]
    check("the phone sees it from outside", len(waiting) == 1, waiting)
    eq("Got it is taken", viewer.post(f"/remote-app/crew/notification/{waiting[0]['token']}").status_code, 200)
    eq("and it is gone", viewer.get("/remote-app/crew/api/notifications").json()["notifications"], [])

    section("nothing but the list")
    boss = relay.viewer()
    eq("the Owner signs in", sign_in(boss, "owner").status_code, 303)
    for path in ("/remote-app/admin", "/remote-app/admin/login", "/remote-app/api/admin/users",
                 "/remote-app/api/admin/crew", "/remote-app/home", "/remote-app/crew"):
        eq(f"GET {path} is not there", boss.get(path).status_code, 404)
    eq("an unlisted method is not there", boss.post("/remote-app/crew/api/today", json={}).status_code, 404)
    for path in ("/remote-app//api/admin/me", "/remote-app/crew/api/%74oday"):
        eq(f"{path} is not read two ways", boss.get(path).status_code, 404)
    check("the panel is still not on the viewer port", boss.get("/api/admin/users").status_code in (403, 404))
    check("…nor is its sign-in", boss.post("/admin/login", data={"username": "owner", "password": PASSWORD}).status_code in (403, 404))

    section("switched off again")
    setting(owner, "off")
    eq("a session made before stops working", viewer.get("/remote-app/crew/api/today").status_code, 403)

done()
