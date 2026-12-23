"""The audit log (#172) over HTTP, against the running servers (#663): sign-ins, failed sign-ins, user and role changes,
settings changes, API tokens, who may read the log, its filters and its pages.

Pruning old entries is relay-auth's own test (`native/relay-auth/tests/auth.rs`, `the_audit_log_records_searches_and_prunes`).

Run: .venv/bin/python tests/test_audit_live.py
"""
from __future__ import annotations

import json
import sqlite3
import sys
from contextlib import closing
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import PASSWORD, Live, skip_without_server  # noqa: E402

skip_without_server()

with Live() as relay:
    owner = relay.owner()
    me = owner.get("/api/admin/me").json()["user"]

    def log(**query) -> list[dict]:
        r = owner.get("/api/admin/audit", params=query)
        assert r.status_code == 200, r.text
        return r.json()["entries"]

    def last(kind: str | None = None) -> dict:
        rows = log(kind=kind) if kind else log()
        return rows[0] if rows else {}

    with section("sign-ins"):
        e = last("auth.password")
        eq("a password sign-in is recorded against the person", (e.get("actor_id"), e.get("actor_username")), (me["id"], "owner"))
        eq("…with the address it came from", e.get("ip"), "127.0.0.1")

        anon = relay.anonymous()
        anon.post("/admin/login", data={"username": "my secret pass", "password": "x"})
        e = last("auth.failed")
        eq("an unknown username is never written (it may be a password typed in the wrong box)", e.get("target"), "(unknown username)")
        check("…anywhere in the entry", "secret" not in json.dumps(e), e)

        anon.post("/admin/login", data={"username": "owner", "password": "wrong one"})
        e = last("auth.failed")
        eq("a wrong password is a failed sign-in against that account",
           (e.get("actor_id"), e.get("target"), e["detail"].get("reason")), (None, "owner", "bad_login"))

        made = owner.post("/api/admin/users", json={"username": "offuser", "name": "Off User", "role": "viewer", "password": "temp pass 1"})
        off_id = made.json()["user"]["id"]
        owner.put(f"/api/admin/users/{off_id}", json={"disabled": True})
        anon.post("/admin/login", data={"username": "offuser", "password": "temp pass 1"})
        e = last()
        eq("a turned-off account's sign-in is recorded as refused", (e["action"], e["detail"]["reason"]), ("auth.failed", "disabled"))

        viewer = relay.user("viewer")
        viewer.post("/admin/logout")
        e = last("auth.signout")
        eq("signing out is recorded against the person", e.get("actor_username"), "viewer")

    with section("user and role changes"):
        r = owner.post("/api/admin/users", json={"username": "newbie", "name": "New Bie", "role": "operator", "password": "temp pass 2"})
        eq("adding a user succeeds", r.status_code, 200)
        e = last()
        eq("…and is recorded with who, whom and the role",
           (e["action"], e["actor_id"], e["target"], e["detail"]), ("user.create", me["id"], "newbie", {"role": "operator"}))
        check("…never the temporary password", "temp pass" not in json.dumps(e), e)
        nid = r.json()["user"]["id"]

        owner.put(f"/api/admin/users/{nid}", json={"role": "admin"})
        e = last()
        eq("a role change records from and to", (e["action"], e["detail"]["changes"]), ("user.update", {"role": ["operator", "admin"]}))
        check("…in words", "from Operator to Admin" in e["summary"], e["summary"])
        owner.put(f"/api/admin/users/{nid}", json={"disabled": True})
        eq("turning someone off is recorded", last()["detail"]["changes"], {"disabled": [False, True]})

        owner.post(f"/api/admin/users/{nid}/password", json={"password": "another temp 1"})
        eq("a password reset is recorded, not the password", (last()["action"], last()["target"]), ("user.password_reset", "newbie"))
        check("…the password nowhere", "another temp" not in json.dumps(last()))
        owner.delete(f"/api/admin/users/{nid}")
        eq("deleting a user is recorded with their name", (last()["action"], last()["target"]), ("user.delete", "newbie"))

        before = log()
        r = owner.delete(f"/api/admin/users/{me['id']}")
        check("a refused change is refused", r.status_code >= 400, r.status_code)
        eq("…and leaves no entry", log(), before)

    with section("every admin change"):
        r = owner.post("/api/admin/config", json={"history_lines": 66, "openai_api_key": "sk-very-secret"})
        eq("a settings change succeeds", r.status_code, 200)
        e = last()
        eq("…is recorded with the fields' names", (e["action"], e["detail"]), ("settings.change", {"fields": ["history_lines", "openai_api_key"]}))
        check("…never their values", "sk-very-secret" not in json.dumps(e), e)

        before = log()
        owner.get("/api/admin/status")
        eq("reading changes nothing in the log", log(), before)
        owner.put("/api/admin/me/prefs/user/zz.layout", json={"value": 1})
        eq("a saved preference is left out", log(), before)

    with section("API tokens"):
        admin = relay.user("admin")
        r = admin.post("/api/admin/me/tokens", json={"name": "Stream deck", "days": 30})
        secret = r.json()["secret"]
        eq("making a token is recorded with its name", (last()["action"], last()["target"]), ("token.create", "Stream deck"))
        check("…not its secret", secret not in json.dumps(last()))
        token = relay.client(headers={"Authorization": "Bearer " + secret})
        token.post("/api/admin/config", json={"history_lines": 55})
        e = last()
        eq("a change made with a token names the person and the token", (e["actor_username"], e["token_name"]), ("admin", "Stream deck"))
        eq("a token cannot read the log", token.get("/api/admin/audit").status_code, 403)

    with section("reading the log"):
        eq("signed out cannot read the log", relay.anonymous().get("/api/admin/audit").status_code, 401)
        eq("a viewer cannot", relay.user("viewer").get("/api/admin/audit").status_code, 403)
        eq("an operator cannot", relay.user("operator").get("/api/admin/audit").status_code, 403)
        eq("an admin can", admin.get("/api/admin/audit").status_code, 200)
        body = owner.get("/api/admin/audit").json()
        check("it answers entries, people, kinds and how long they are kept",
              {"entries", "more", "people", "kinds", "keep_days"} <= set(body) and body["keep_days"] == 90, sorted(body))
        admin_id = admin.get("/api/admin/me").json()["user"]["id"]
        check("…people by id and name", any(p["id"] == admin_id and p["username"] == "admin" for p in body["people"]), body["people"])
        only = log(who=admin_id)
        check("filter by person", only and all(x["actor_id"] == admin_id for x in only))
        check("filter to the system", all(x["actor_id"] is None for x in log(who="system")))
        kind = log(kind="auth")
        check("filter by kind", kind and all(x["action"].startswith("auth.") for x in kind))
        found = log(q="Stream d")
        check("search the text", found and all("Stream d" in (x["token_name"] + x["target"] + x["summary"]) for x in found))
        eq("a search's wildcards are literal", log(q="%%"), [])
        everything = log()
        ids = [x["id"] for x in everything]
        check("newest first", ids == sorted(ids, reverse=True), ids)
        later = log(before=ids[2])
        eq("`before` pages on from the last id shown", [x["id"] for x in later[:3]], ids[3:6])

    with section("lock-out (last: it holds this client's sign-ins for a while)"):
        locked = relay.anonymous()
        for _ in range(7):
            locked.post("/admin/login", data={"username": "owner", "password": "wrong"})
        eq("the lock-out is recorded once, not each refusal during it", len(log(kind="auth.locked")), 1)
        eq("the sign-in is refused while it holds",
           locked.post("/admin/login", data={"username": "owner", "password": PASSWORD}).status_code, 429)

    with section("a broken log (last: the table is gone for good)"):
        with closing(sqlite3.connect(next(Path(relay.home).rglob("relay.db")))) as db, db:
            db.execute("drop table audit_log")
        r = owner.post("/api/admin/config", json={"history_lines": 77})
        eq("a change still goes through when it cannot be recorded", r.status_code, 200)
        r = owner.get("/api/admin/audit")
        check("reading the log fails", r.status_code >= 500, r.status_code)
        check("without the database's own words", not any(w in r.text.lower() for w in ("sql", "no such table", "audit_log")), r.text[:200])

done()
