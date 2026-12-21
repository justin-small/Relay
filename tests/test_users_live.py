"""The users API over HTTP against the running servers (#663): the list's shape, creating accounts, the forced password
change, the rank rules, the last Owner, sign-out, reset, turning off, deleting, and a person's own PIN and password.

The sentences are the ones in native/relay-auth/src/error.rs.

Run:.venv/bin/python tests/test_users_live.py
"""
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import PASSWORD, Live, skip_without_server  # noqa: E402

skip_without_server()
MSG = {
    "role_too_high": "You cannot give a role higher than your own.",
    "username_taken": "That username is already taken.",
    "bad_username": "A username is 3 to 32 characters: letters, digits, dot, dash or underscore.",
    "bad_role": "That is not a role.",
    "bad_password": "A password is 8 to 200 characters.",
    "wrong_password": "The password is wrong.",
    "same_password": "Choose a different password from the current one.",
    "account_above_you": "You cannot change an account with a higher role than yours.",
    "self_action": "You cannot turn off or delete your own account.",
    "last_owner": "There must always be one active owner.",
    "bad_pin": "A PIN is 4 to 8 digits.",
}
LEAK = ("password_hash", "pin_hash", "token_hash", "scrypt$")


def detail(r):
    try:
        return r.json().get("detail")
    except Exception:  # noqa: BLE001
        return None


def login(c, username, password=PASSWORD):
    return c.post("/admin/login", data={"username": username, "password": password})


with Live() as relay:
    owner = relay.owner()
    admin, operator, viewer = relay.user("admin"), relay.user("operator"), relay.user("viewer")
    ids = {u["username"]: u["id"] for u in owner.get("/api/admin/users").json()["users"]}

    with section("the list"):
        body = admin.get("/api/admin/users").json()
        eq("the users list has the contract's shape", sorted(body), ["building_roles", "buildings", "permissions", "roles", "users"])
        eq("roles", body["roles"], [{"id": "member", "label": "Member", "rank": 1}, {"id": "viewer", "label": "Viewer", "rank": 2},
                                    {"id": "operator", "label": "Operator", "rank": 3}, {"id": "admin", "label": "Admin", "rank": 4},
                                    {"id": "owner", "label": "Owner", "rank": 5}])
        eq("permissions carry id, label, group, min_role", sorted(body["permissions"][0]), ["group", "id", "label", "min_role"])
        row = next(u for u in body["users"] if u["username"] == "owner")
        eq("a user row", sorted(row), ["building_roles", "created", "disabled", "id", "last_login", "must_change_password", "name",
                                       "pin_set", "role", "username"])
        check("timestamps are ISO 8601 strings", isinstance(row["created"], str) and "T" in row["created"], row)
        for role, c in (("viewer", viewer), ("operator", operator)):
            eq(f"{role} cannot list users", c.get("/api/admin/users").status_code, 403)

    with section("creating accounts"):
        r = admin.post("/api/admin/users", json={"username": "Newbie", "name": "New Bie", "role": "viewer", "password": "temporary one"})
        eq("an admin creates a viewer", r.status_code, 200)
        made = r.json()["user"]
        eq("…the response is the user, with a pending password change",
           (sorted(made), made["username"], made["role"], made["must_change_password"]),
           (["disabled", "id", "must_change_password", "name", "pin_set", "role", "username"], "newbie", "viewer", True))
        check("…no hashes in it", not any(k in r.text for k in LEAK))
        r = admin.post("/api/admin/users", json={"username": "boss2", "name": "Boss", "role": "owner", "password": "temporary one"})
        eq("an admin cannot create an owner", (r.status_code, detail(r)), (403, MSG["role_too_high"]))
        r = admin.post("/api/admin/users", json={"username": "newbie", "name": "Dup", "role": "viewer", "password": "temporary one"})
        eq("a taken username is a 409", (r.status_code, detail(r)), (409, MSG["username_taken"]))
        r = admin.post("/api/admin/users", json={"username": "ab", "name": "Short", "role": "viewer", "password": "temporary one"})
        eq("a bad username is a 400", (r.status_code, detail(r)), (400, MSG["bad_username"]))
        r = admin.post("/api/admin/users", json={"username": "okname", "name": "Ok", "role": "king", "password": "temporary one"})
        eq("a bad role is a 400", (r.status_code, detail(r)), (400, MSG["bad_role"]))
        r = admin.post("/api/admin/users", json={"username": "okname", "name": "Ok", "role": "viewer", "password": "short"})
        eq("a short password is a 400", (r.status_code, detail(r)), (400, MSG["bad_password"]))
        r = admin.post("/api/admin/users", json={"username": 5, "name": ["x"], "role": {}, "password": None})
        eq("values of the wrong type are a 400, not a 500", r.status_code, 400)
        eq("an operator cannot create users", operator.post("/api/admin/users", json={}).status_code, 403)

    with section("the forced password change"):
        nb = relay.anonymous()
        eq("the temporary password signs in", login(nb, "newbie", "temporary one").status_code, 303)
        page = nb.get("/admin")
        check("the admin page is the change-password form", 'action="/admin/password"' in page.text and 'name="current"' in page.text
              and 'autocomplete="new-password"' in page.text and 'name="confirm"' in page.text, page.text[:200])
        check("…and not the admin page", '<h1 class="brand">' not in page.text)
        for path in ("/api/admin/status", "/api/admin/state", "/api/admin/modules"):
            r = nb.get(path)
            eq(f"pending change: {path} is 403 password_change_required", (r.status_code, detail(r)), (403, "password_change_required"))
        r = nb.post("/api/admin/me/pin", json={})
        eq("pending change: /api/admin/me/pin is 403 password_change_required", (r.status_code, detail(r)), (403, "password_change_required"))
        r = nb.get("/api/admin/me")
        eq("…but /me still works", r.status_code, 200)
        check("…and says a change is pending", r.json()["user"]["must_change_password"] is True)  # compared, not printed: CodeQL treats it as a password
        nb2 = relay.anonymous()
        login(nb2, "newbie", "temporary one")                       # a second browser
        r = nb.post("/admin/password", data={"current": "wrong wrong", "new": "my new password", "confirm": "my new password"})
        eq("the form: a wrong current password", (r.status_code, MSG["wrong_password"] in r.text), (403, True))
        check("…echoes no password", "my new password" not in r.text and "wrong wrong" not in r.text)
        r = nb.post("/admin/password", data={"current": "temporary one", "new": "my new password", "confirm": "typo typo typo"})
        eq("the form: new and confirm differ", r.status_code, 400)
        r = nb.post("/admin/password", data={"current": "temporary one", "new": "temporary one", "confirm": "temporary one"})
        eq("the form: the same password again", (r.status_code, MSG["same_password"] in r.text), (400, True))
        r = nb.post("/admin/password", data={"current": "temporary one", "new": "short", "confirm": "short"})
        eq("the form: too short", (r.status_code, MSG["bad_password"] in r.text), (400, True))
        r = nb.post("/admin/password", data={"current": "temporary one", "new": "my new password", "confirm": "my new password"})
        eq("the form: a good change redirects to /admin", (r.status_code, r.headers["location"]), (303, "/admin"))
        check("…and now the admin page opens", '<h1 class="brand">' in nb.get("/admin").text)
        eq("…and the API", nb.get("/api/admin/status").status_code, 200)
        check("…and /me says nothing is pending", nb.get("/api/admin/me").json()["user"]["must_change_password"] is False)  # compared, not printed: CodeQL treats it as a password
        eq("their other browser was signed out by the change", nb2.get("/api/admin/me").status_code, 401)
        eq("the old password no longer signs in", login(relay.anonymous(), "newbie", "temporary one").status_code, 401)
        eq("signed out, the password form posts go to the sign-in",
           relay.anonymous().post("/admin/password", data={"current": "a", "new": "b", "confirm": "b"}).headers["location"], "/admin")

        admin.post("/api/admin/users", json={"username": "second", "name": "Second", "role": "operator", "password": "temporary two"})
        sc = relay.anonymous()
        login(sc, "second", "temporary two")
        r = sc.post("/api/admin/me/password", json={"current": "bad bad bad", "new": "another password"})
        eq("JSON: wrong current password", (r.status_code, detail(r)), (403, MSG["wrong_password"]))
        r = sc.post("/api/admin/me/password", json={"current": "temporary two", "new": "another password"})
        eq("JSON: change works while pending", (r.status_code, r.json()), (200, {"ok": True}))
        eq("JSON: and the same session carries on", sc.get("/api/admin/status").status_code, 200)

    with section("rank rules"):
        owner_id, admin_id, op_id, view_id = (ids[n] for n in ("owner", "admin", "operator", "viewer"))
        r = admin.put(f"/api/admin/users/{owner_id}", json={"name": "Hacked"})
        eq("an admin cannot change an owner", (r.status_code, detail(r)), (403, MSG["account_above_you"]))
        r = admin.post(f"/api/admin/users/{owner_id}/password", json={"password": "hacked hacked"})
        eq("an admin cannot reset an owner's password", (r.status_code, detail(r)), (403, MSG["account_above_you"]))
        eq("…and the owner still signs in with the old one", login(relay.anonymous(), "owner").status_code, 303)
        r = admin.delete(f"/api/admin/users/{owner_id}")
        eq("an admin cannot delete an owner", (r.status_code, detail(r)), (403, MSG["account_above_you"]))
        r = admin.post(f"/api/admin/users/{owner_id}/signout")
        eq("an admin cannot sign an owner out", (r.status_code, detail(r)), (403, MSG["account_above_you"]))
        r = admin.put(f"/api/admin/users/{op_id}", json={"role": "owner"})
        eq("an admin cannot promote to owner", (r.status_code, detail(r)), (403, MSG["role_too_high"]))
        r = admin.put(f"/api/admin/users/{admin_id}", json={"disabled": True})
        eq("nobody turns themself off", (r.status_code, detail(r)), (403, MSG["self_action"]))
        r = admin.delete(f"/api/admin/users/{admin_id}")
        eq("nobody deletes themself", (r.status_code, detail(r)), (403, MSG["self_action"]))
        r = admin.put(f"/api/admin/users/{op_id}", json={"disabled": "yes"})
        eq("a non-boolean 'disabled' is a 400", r.status_code, 400)
        eq("an unknown user is a 404", (admin.put("/api/admin/users/99999", json={"name": "x"}).status_code,
                                        admin.delete("/api/admin/users/99999").status_code), (404, 404))
        r = admin.put(f"/api/admin/users/{view_id}", json={"name": "Renamed Viewer", "role": "operator"})
        eq("an admin renames and promotes a viewer to operator",
           (r.status_code, r.json()["user"]["name"], r.json()["user"]["role"]), (200, "Renamed Viewer", "operator"))
        eq("…the viewer client's next request sees the new role", viewer.get("/api/admin/recordings").status_code, 200)
        admin.put(f"/api/admin/users/{view_id}", json={"name": "Viewer", "role": "viewer"})
        eq("…and back down again at once", viewer.get("/api/admin/recordings").status_code, 403)

    with section("the last Owner"):
        r = owner.put(f"/api/admin/users/{owner_id}", json={"role": "admin"})
        eq("the last owner cannot be demoted", (r.status_code, detail(r)), (409, MSG["last_owner"]))
        r = owner.put(f"/api/admin/users/{owner_id}", json={"disabled": True})
        eq("…nor turned off (by themself)", (r.status_code, detail(r)), (403, MSG["self_action"]))
        r = owner.post("/api/admin/users", json={"username": "owner2", "name": "Owner Two", "role": "owner", "password": "temporary one"})
        eq("an owner creates an owner", r.status_code, 200)
        owner2_id = r.json()["user"]["id"]
        eq("with two, one can be demoted", owner.put(f"/api/admin/users/{owner2_id}", json={"role": "admin"}).status_code, 200)
        eq("…and an admin cannot put them back", admin.put(f"/api/admin/users/{owner2_id}", json={"role": "owner"}).status_code, 403)
        owner.put(f"/api/admin/users/{owner2_id}", json={"role": "owner"})
        eq("an owner deletes another owner while one other remains", owner.delete(f"/api/admin/users/{owner2_id}").status_code, 200)
        eq("…and then the one left is protected again", owner.put(f"/api/admin/users/{owner_id}", json={"role": "admin"}).status_code, 409)

    with section("sign-out, reset, turning off and deleting: the other person's next request"):
        def user_id(name: str) -> int:
            return next(u["id"] for u in owner.get("/api/admin/users").json()["users"] if u["username"] == name)

        tmp = relay.user("operator", "tempop")
        tid = user_id("tempop")
        r = admin.post(f"/api/admin/users/{tid}/signout")
        eq("an admin signs an operator out", (r.status_code, r.json()), (200, {"ok": True}))
        eq("…their next request is 401", tmp.get("/api/admin/me").status_code, 401)
        tmp = relay.anonymous()
        login(tmp, "tempop")
        r = admin.post(f"/api/admin/users/{tid}/password", json={"password": "reset reset 1"})
        eq("an admin resets their password", (r.status_code, r.json()), (200, {"ok": True}))
        eq("…which ends their sessions", tmp.get("/api/admin/me").status_code, 401)
        t2 = relay.anonymous()
        login(t2, "tempop", "reset reset 1")
        check("…and the new one is temporary", t2.get("/api/admin/me").json()["user"]["must_change_password"] is True)  # compared, not printed: CodeQL treats it as a password
        r = admin.put(f"/api/admin/users/{tid}", json={"disabled": True})
        eq("an admin turns an operator off", (r.status_code, r.json()["user"]["disabled"]), (200, True))
        eq("…their next request is 401", t2.get("/api/admin/me").status_code, 401)
        eq("…and they cannot sign in", login(relay.anonymous(), "tempop", "reset reset 1").status_code, 403)
        admin.put(f"/api/admin/users/{tid}", json={"disabled": False})
        t3 = relay.anonymous()
        login(t3, "tempop", "reset reset 1")
        r = admin.delete(f"/api/admin/users/{tid}")
        eq("an admin deletes an operator", r.status_code, 200)
        eq("…their session is gone", t3.get("/api/admin/me").status_code, 401)

    with section("a person's own PIN and password"):
        me_c = relay.user("operator", "selfserve")
        r = me_c.post("/api/admin/me/pin", json={"password": "bad bad bad", "pin": "1234"})
        eq("a PIN needs the right password", (r.status_code, detail(r)), (403, MSG["wrong_password"]))
        r = me_c.post("/api/admin/me/pin", json={"password": PASSWORD, "pin": "12"})
        eq("a PIN is 4 to 8 digits", (r.status_code, detail(r)), (400, MSG["bad_pin"]))
        r = me_c.post("/api/admin/me/pin", json={"password": PASSWORD, "pin": "4321"})
        eq("a PIN is set", (r.status_code, r.json()), (200, {"ok": True, "pin_set": True}))
        eq("…and /me says so", me_c.get("/api/admin/me").json()["pin_set"], True)
        r = me_c.delete("/api/admin/me/pin")
        eq("a PIN is cleared", (r.status_code, r.json()["pin_set"]), (200, False))
        other = relay.anonymous()
        login(other, "selfserve")
        r = me_c.post("/api/admin/me/password", json={"current": PASSWORD, "new": "brand new password"})
        eq("changing your own password", r.status_code, 200)
        eq("…keeps this browser signed in", me_c.get("/api/admin/me").status_code, 200)
        eq("…and signs the other one out", other.get("/api/admin/me").status_code, 401)
        eq("…the new password works", login(relay.anonymous(), "selfserve", "brand new password").status_code, 303)

    with section("nothing sensitive in any of it"):
        for label, path in (("users", "/api/admin/users"), ("me", "/api/admin/me"), ("state", "/api/admin/state"),
                            ("devices", "/api/admin/trusted-devices")):
            resp = owner.get(path)
            check(f"no hashes in the {label} response", not any(k in resp.text for k in LEAK), resp.text[:100])

done()
