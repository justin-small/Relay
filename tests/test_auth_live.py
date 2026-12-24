"""First-run setup, sign-in, cookies, lock-out, sign-out and the roles, over HTTP against the running servers (#663).

The setup token and code from config.json, and whose forwarded address counts, are the server's own tests
(`native/relay-server/tests/accounts.rs`). The permission table below is every module's.

Run: .venv/bin/python tests/test_auth_live.py
"""
from __future__ import annotations

import concurrent.futures
import json
import re
import sqlite3
import sys
from contextlib import closing
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import PASSWORD, Live, skip_without_server  # noqa: E402

skip_without_server()


def cookie_attrs(r, name):
    for h in r.headers.get_list("set-cookie"):
        if h.lower().startswith(name.lower() + "="):
            return h.lower()
    return ""


def login(c, username, password=PASSWORD):
    return c.post("/admin/login", data={"username": username, "password": password})


with Live() as relay:
    with section("first run"):
        c = relay.anonymous()
        r = c.get("/admin")
        check("no users: the first-run form", 'action="/admin/setup"' in r.text and "Set up Relay" in r.text)
        for field in ("api_key", "username", "name", "password", "confirm"):
            check(f"…has a {field} field", f'name="{field}"' in r.text)
        check("from this machine it has no setup-token field", 'name="token"' not in r.text)
        eq("no header is a way in", c.get("/api/admin/state").status_code, 401)

        form = {"username": "owner", "name": "The Boss", "password": PASSWORD, "confirm": PASSWORD}
        r = c.post("/admin/setup", data={**form, "confirm": "different"})
        eq("passwords that differ are refused", r.status_code, 400)
        check("…and the password is not echoed", PASSWORD not in r.text)
        r = c.post("/admin/setup", data={**form, "username": "!"})
        eq("a bad username is refused", r.status_code, 400)
        eq("none of that made a user", c.get("/api/admin/state").status_code, 401)

        def setup_once(i: int) -> tuple[int, int]:
            return i, relay.anonymous().post("/admin/setup", data={**form, "username": f"racer{i}"}).status_code

        with concurrent.futures.ThreadPoolExecutor(6) as pool:
            got = list(pool.map(setup_once, range(6)))
        eq("six simultaneous valid setups: one wins, the rest are refused", sorted(code for _, code in got), [303] + [403] * 5)
        winner = next(f"racer{i}" for i, code in got if code == 303)

        r = relay.anonymous().post("/admin/setup", data=form)
        eq("a later setup is refused", r.status_code, 403)
        check("…with the sign-in form", 'action="/admin/login"' in r.text)
        r = relay.anonymous().get("/admin")
        check("signed out with users: the sign-in form, no setup-token field",
              'action="/admin/login"' in r.text and 'name="token"' not in r.text and 'name="username"' in r.text)
        check("…with autocomplete hints", 'autocomplete="username"' in r.text and 'autocomplete="current-password"' in r.text)

        boss = relay.anonymous()
        eq("the one Owner signs in", login(boss, winner).status_code, 303)
        eq("…and the others made no account", [u["username"] for u in boss.get("/api/admin/users").json()["users"]], [winner])
        # The helpers below make further accounts through this Owner.
        relay.owner_name = winner
        relay._owner_ready = True

    with section("sign-in"):
        c = relay.anonymous()
        r = login(c, winner, "wrong password")
        eq("a wrong password is a 401", r.status_code, 401)
        check("…and the password is never echoed", "wrong password" not in r.text)
        check("…the username is", f'value="{winner}"' in r.text)
        r2 = login(c, "nobody-here", "wrong password")
        eq("an unknown user looks the same", (r2.status_code, r2.text.count("Wrong") > 0 or r2.text.count("wrong") > 0), (401, r.text.count("Wrong") > 0 or r.text.count("wrong") > 0))
        eq("an empty form is a 401, not a 422", c.post("/admin/login", data={}).status_code, 401)

        c = relay.anonymous()
        r = login(c, winner.upper() + " ")
        eq("the username is not case or space sensitive", r.status_code, 303)
        attrs = cookie_attrs(r, "relay_admin")
        check("the session cookie is HttpOnly", "httponly" in attrs, attrs)
        check("…SameSite=Strict", "samesite=strict" in attrs, attrs)
        check("…path /", "path=/" in attrs, attrs)
        check("…Secure on the panel's https", "secure" in attrs, attrs)
        m = re.search(r"max-age=(\d+)", attrs)
        eq("…and lasts 30 days", int(m.group(1)) if m else None, 30 * 24 * 3600)
        token = c.cookies.get("relay_admin")
        check("the cookie is not the password", token and PASSWORD not in token)
        eq("it signs in", c.get("/api/admin/me").status_code, 200)

        sleeper = relay.user("operator", "sleeper")
        owner = relay.anonymous()
        login(owner, winner)
        sid = next(u["id"] for u in owner.get("/api/admin/users").json()["users"] if u["username"] == "sleeper")
        owner.put(f"/api/admin/users/{sid}", json={"disabled": True})
        r = login(relay.anonymous(), "sleeper")
        eq("a disabled user is refused", r.status_code, 403)
        eq("…and a wrong password for them is just a bad login", login(relay.anonymous(), "sleeper", "nope nope nope").status_code, 401)

    with section("logout"):
        c = relay.user("viewer")
        old = c.cookies.get("relay_admin")
        eq("signed in", c.get("/api/admin/me").status_code, 200)
        r = c.post("/admin/logout")
        eq("logout redirects", (r.status_code, r.headers["location"]), (303, "/admin"))
        check("…and clears the cookie", "relay_admin=" in r.headers.get("set-cookie", "") and "max-age=0" in r.headers["set-cookie"].lower())
        c.cookies.set("relay_admin", old)
        eq("a copy of the old cookie is dead", c.get("/api/admin/me").status_code, 401)
        eq("logging out signed out is harmless", relay.anonymous().post("/admin/logout").status_code, 303)

    with section("the roles, signed in"):
        ROLE_NAMES = ("member", "viewer", "operator", "admin", "owner")
        RANK = {r: i + 1 for i, r in enumerate(ROLE_NAMES)}
        # The catalogue, written out here independently of the server's.
        MIN_ROLE = {
            "admin.open": "viewer", "alerts.send": "member",
            "session.view": "viewer", "session.control": "operator", "audio.manage": "admin", "targets.manage": "operator",
            "panels.view": "viewer", "panels.manage": "admin", "alerts.view": "viewer", "alerts.manage": "admin", "alerts.history": "admin",
            "overlays.view": "viewer", "overlays.manage": "operator", "boards.view": "member", "boards.manage": "admin", "recordings.view": "operator",
            "recordings.manage": "admin", "schedules.view": "viewer", "schedules.manage": "admin", "screens.view": "viewer", "screens.manage": "admin",
            "blocklist.manage": "admin", "settings.view": "viewer", "settings.manage": "admin",
            "credentials.manage": "owner", "modules.view": "viewer", "modules.manage": "admin", "connections.view": "admin", "connections.manage": "admin", "helpers.view": "admin", "helpers.manage": "admin", "spare.manage": "owner", "users.view": "admin",
            "network.view": "viewer", "network.manage": "admin",
            "automation.view": "viewer", "automation.manage": "admin",
            "users.manage": "admin", "tokens.own": "admin", "tokens.manage": "owner", "audit.view": "admin", "timeline.view": "operator",
            "planning_center.view": "viewer", "planning_center.chart": "viewer", "planning_center.control": "operator", "planning_center.manage": "admin",
            "propresenter.view": "viewer", "propresenter.control": "operator", "propresenter.manage": "admin",
            "remote_access.view": "viewer", "remote_access.manage": "admin",
            "signage.view": "viewer", "signage.manage": "admin",
            "intercom.use": "member", "intercom.view": "viewer", "intercom.live": "operator", "intercom.manage": "admin",
            "intercom_remote.view": "viewer", "intercom_remote.manage": "admin",
            "signage_web.view": "viewer", "signage_web.manage": "admin",
            "alert_events.view": "viewer", "alert_events.manage": "admin",
            "button_surface.view": "viewer", "button_surface.manage": "admin",
            "blackmagic.view": "viewer", "blackmagic.control": "operator", "blackmagic.manage": "admin",
            "lighting.view": "viewer", "lighting.control": "operator", "lighting.manage": "admin",
            "ndi.view": "viewer", "ndi.manage": "admin",
            "obs.view": "viewer", "obs.control": "operator", "obs.manage": "admin",
            "reaper.view": "viewer", "reaper.control": "operator", "reaper.manage": "admin",
            "ableton.view": "viewer", "ableton.control": "operator", "ableton.manage": "admin",
            "audio_mixers.view": "viewer", "audio_mixers.control": "operator", "audio_mixers.manage": "admin",
    "stage_timer.view": "viewer", "stage_timer.control": "operator", "stage_timer.manage": "admin",
            "youtube.view": "viewer", "youtube.publish": "operator", "youtube.manage": "admin",
            "unifi.view": "viewer", "unifi.manage": "admin",
            "ups.view": "viewer", "ups.manage": "admin",
            "furman.view": "viewer", "furman.control": "operator", "furman.manage": "admin",
            "network_discovery.view": "operator", "network_discovery.manage": "admin",
            "tally_arbiter.view": "viewer", "tally_arbiter.manage": "admin",
            "wireless_mics.view": "viewer", "wireless_mics.manage": "admin",
    "rf_monitor.view": "viewer", "rf_monitor.control": "operator", "rf_monitor.manage": "admin",
            "open_sound_meter.view": "viewer", "open_sound_meter.manage": "admin",
            "song_key.view": "viewer", "song_key.control": "operator", "song_key.manage": "admin",
            "dmx.view": "viewer", "dmx.control": "operator", "dmx.manage": "admin",
            "music.view": "viewer", "music.control": "operator",
            "cameras.view": "viewer", "cameras.control": "operator", "cameras.manage": "admin",
            "dante.view": "viewer", "dante.control": "operator", "dante.manage": "admin",
            "signalmap.view": "viewer", "signalmap.manage": "admin",
            "talkback.read": "member", "talkback.view": "operator", "talkback.control": "operator", "talkback.manage": "admin",
            "prodmesh_rta.view": "viewer", "prodmesh_rta.manage": "admin",
            "parent_paging.view": "viewer", "parent_paging.control": "operator", "parent_paging.manage": "admin",
            "mcp.use": "operator", "mcp.manage": "admin",
            "crew.use": "member", "crew.view": "viewer", "crew.manage": "admin", "crew.page": "operator", "crew.chat": "member", "crew.checkin": "member", "crew.checklist": "member", "crew.checklist_edit": "operator", "crew.resources": "member", "crew.resources_edit": "operator", "crew.moderate": "operator", "crew.activity": "operator", "crew.nosound": "member",
        }
        clients = {role: relay.user(role) if role != "owner" else relay.owner() for role in ROLE_NAMES}
        universe = set(clients["owner"].get("/api/admin/me").json()["permissions"])
        eq("every permission the Owner has is in the independent table", sorted(universe - set(MIN_ROLE)), [])
        eq("and every one in the table is still there", sorted(set(MIN_ROLE) - universe), [])
        for role in ROLE_NAMES:
            me = clients[role].get("/api/admin/me").json()
            eq(f"{role}: /me has the contract's shape", sorted(me), ["buildings", "device", "permissions", "pin_set", "prefs", "user"])
            eq(f"{role}: user fields", sorted(me["user"]), ["id", "must_change_password", "name", "role", "username"])
            eq(f"{role}: device", me["device"], {"trusted": False, "name": None})
            want = sorted(p for p in universe if RANK[role] >= RANK[MIN_ROLE[p]])
            eq(f"{role}: permissions are exactly the catalogue's", me["permissions"], want)
            r = clients[role].get("/admin")
            if role == "member":
                check("member: /admin sends it to its home page", r.status_code == 303 and r.headers["location"] == "/home", r.status_code)
            else:
                check(f"{role}: the admin page opens", r.status_code == 200 and '<h1 class="brand"' in r.text, r.status_code)

    with section("pages and config fields, by role"):
        eq("/admin/flash signed out: the sign-in form", 'action="/admin/login"' in relay.anonymous().get("/admin/flash").text, True)
        for role in ("viewer", "operator"):
            eq(f"/admin/flash needs panels.manage: {role} is refused", clients[role].get("/admin/flash").status_code, 403)
        for role in ("admin", "owner"):
            eq(f"/admin/flash: {role} may", clients[role].get("/admin/flash").status_code, 200)

        def cfg():
            return clients["owner"].get("/api/admin/state").json()["config"]

        before = cfg()
        for role in ("viewer", "operator"):
            eq(f"{role} cannot change audio", clients[role].post("/api/admin/config", json={"audio_lane": 2}).status_code, 403)
        eq("an operator cannot change appearance", clients["operator"].post("/api/admin/config", json={"default_font_px": 44}).status_code, 403)
        eq("an operator cannot change a blocklist", clients["operator"].post("/api/admin/config", json={"blocklist": "x"}).status_code, 403)
        eq("a viewer can post nothing at all, harmlessly", clients["viewer"].post("/api/admin/config", json={}).status_code, 200)
        eq("a viewer cannot change anything", clients["viewer"].post("/api/admin/config", json={"history_lines": 9}).status_code, 403)
        eq("nothing was saved by any of that", cfg(), before)
        r = clients["admin"].post("/api/admin/config", json={"openai_api_key": "sk-admin-try"})
        eq("an admin cannot set the OpenAI key", (r.status_code, r.json().get("detail")), (403, "Not allowed"))
        eq("…and it was not saved", cfg()["openai_api_key_set"], False)
        r = clients["admin"].post("/api/admin/config", json={"default_font_px": 41, "openai_api_key": "sk-admin-try"})
        eq("a mixed body is refused whole", r.status_code, 403)
        eq("…and the permitted half was not applied either", cfg()["default_font_px"], before["default_font_px"])
        r = clients["admin"].post("/api/admin/config", json={"default_font_px": 41, "history_lines": 120, "recording": {"keep_runs": 7}})
        eq("an admin changes appearance, history and recording", r.status_code, 200)
        eq("…and it is saved", (cfg()["default_font_px"], cfg()["history_lines"], cfg()["recording"]["keep_runs"]), (41, 120, 7))
        eq("an admin changes the blocklist", clients["admin"].post("/api/admin/config", json={"blocklist": "alpha\nbeta"}).status_code, 200)
        eq("an admin changes the source language", clients["admin"].post("/api/admin/config", json={"source_language": "ENGLISH"}).status_code, 200)
        r = clients["owner"].post("/api/admin/config", json={"openai_api_key": "sk-owner-9999"})
        eq("an owner sets the key", r.status_code, 200)
        eq("…and it is saved", cfg()["openai_api_key_set"], True)
        check("…and never comes back whole", "sk-owner-9999" not in r.text and "sk-owner-9999" not in json.dumps(cfg()))
        cookie_before = clients["owner"].cookies.get("relay_admin")
        r = clients["owner"].post("/api/admin/config", json={"admin_token": "a-new-token-123"})
        eq("the admin_token field is gone: nothing is applied", r.status_code, 200)
        check("…and no cookie was reissued", "set-cookie" not in r.headers and clients["owner"].cookies.get("relay_admin") == cookie_before)
        eq("…and the session still works", clients["owner"].get("/api/admin/me").status_code, 200)
        state = clients["viewer"].get("/api/admin/state")
        eq("a viewer may read the redacted state", state.status_code, 200)
        check("…without the key or the token", "sk-owner-9999" not in state.text and "a-new-token-123" not in state.text)

    with section("lock-out (last: it holds every sign-in from this address for a while)"):
        locker = relay.anonymous()
        codes = [login(locker, winner, "bad bad bad").status_code for _ in range(6)]
        check("failures are 401s until the limit (the earlier ones in this run count), then 429",
              codes[0] == 401 and codes[-1] == 429 and set(codes) <= {401, 429}, codes)
        r = login(locker, winner)
        eq("then even the right password is locked out", r.status_code, 429)
        check("…with a fixed sentence", "Too many attempts" in r.text, r.text[:200])

    with section("a broken database (last: the accounts are gone for good)"):
        with closing(sqlite3.connect(next(Path(relay.home).rglob("relay.db")))) as db, db:
            db.execute("alter table users rename to users_gone")
        r = clients["owner"].get("/api/admin/me")
        check("nobody is let in", r.status_code >= 400, r.status_code)
        check("and no database words come back", not any(w in r.text.lower() for w in ("sql", "no such table", "users_gone")), r.text[:200])

done()
