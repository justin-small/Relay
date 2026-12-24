"""Trusted devices, PIN sign-in, API tokens and the viewer port's blindness, over HTTP against the running servers (#663).

What reads the database (a token stored only as a hash, an expiry moved in the past) is in native/relay-auth/tests.

Run:.venv/bin/python tests/test_credentials_live.py
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import PASSWORD, Live, skip_without_server  # noqa: E402

skip_without_server()

# The sentences of native/relay-auth/src/error.rs, and its TOKENS_PER_USER.
TOKENS_PER_USER = 25
MSG = {
    "bad_device_name": "A device name is 1 to 80 characters.",
    "no_device": "This browser is not a trusted device.",
    "wrong_pin": "That PIN is not right.",
    "bad_token_name": "A token name is 1 to 80 characters.",
    "bad_expiry": "A token expires after 30, 90 or 365 days, or never.",
    "too_many_tokens": "You have the most tokens allowed. Revoke one you no longer use first.",
}


def detail(r):
    try:
        return r.json().get("detail")
    except Exception:  # noqa: BLE001
        return None


def cookie_attrs(r, name):
    for h in r.headers.get_list("set-cookie"):
        if h.lower().startswith(name.lower() + "="):
            return h.lower()
    return ""


def max_age(attrs):
    m = re.search(r"max-age=(\d+)", attrs)
    return int(m.group(1)) if m else None


def login(c, username, password=PASSWORD):
    return c.post("/admin/login", data={"username": username, "password": password})


with Live() as relay:
    owner = relay.owner()
    admin, operator = relay.user("admin"), relay.user("operator")

    def user_id(name: str) -> int:
        return next(u["id"] for u in owner.get("/api/admin/users").json()["users"] if u["username"] == name)

    with section("trusted devices"):
        eq("an operator cannot trust a device", operator.post("/api/admin/trusted-devices", json={"name": "x"}).status_code, 403)
        eq("…nor list them", operator.get("/api/admin/trusted-devices").status_code, 403)
        r = admin.post("/api/admin/trusted-devices", json={"name": ""})
        eq("a device needs a name", (r.status_code, detail(r)), (400, MSG["bad_device_name"]))
        r = admin.post("/api/admin/trusted-devices", json={"name": "Booth iPad"})
        eq("an admin trusts this browser", r.status_code, 200)
        dev = r.json()["device"]
        eq("…the device row", (sorted(dev), dev["name"]), (["created", "created_by", "id", "last_used", "name"], "Booth iPad"))
        attrs = cookie_attrs(r, "relay_device")
        check("…sets the relay_device cookie, HttpOnly SameSite=Strict", "httponly" in attrs and "samesite=strict" in attrs, attrs)
        eq("…for two years", max_age(attrs), 2 * 365 * 24 * 3600)
        check("…Secure, on the panel's https", "secure" in attrs, attrs)
        trusted_token = admin.cookies.get("relay_device")
        r = admin.get("/api/admin/trusted-devices")
        eq("the list has the contract's shape", (sorted(r.json()), sorted(r.json()["devices"][0])),
           (["devices", "this"], ["created", "created_by", "id", "last_used", "name"]))
        eq("…and says which is this browser", r.json()["this"], dev["id"])
        eq("…another browser has none", owner.get("/api/admin/trusted-devices").json()["this"], None)
        eq("/me knows the device", admin.get("/api/admin/me").json()["device"], {"trusted": True, "name": "Booth iPad"})

    with section("PIN sign-in from a trusted browser"):
        pin_c = relay.user("operator", "pinuser")
        pin_c.post("/api/admin/me/pin", json={"password": PASSWORD, "pin": "2468"})
        relay.user("viewer", "nopin")
        uid = str(user_id("pinuser"))

        def browser(trusted: bool = True):
            b = relay.anonymous()
            if trusted:
                b.cookies.set("relay_device", trusted_token)
            return b

        b = browser(False)
        r = b.get("/admin")
        check("an untrusted browser gets the password form, never a PIN picker",
              'action="/admin/login"' in r.text and "/admin/login/pin" not in r.text)
        r = b.post("/admin/login/pin", data={"user_id": uid, "pin": "2468"})
        eq("a PIN does not sign in from an untrusted browser", (r.status_code, MSG["no_device"] in r.text), (401, True))
        check("…and lands on the password form", 'action="/admin/login"' in r.text)
        b = browser()
        r = b.get("/admin")
        check("a trusted browser gets the PIN picker", 'action="/admin/login/pin"' in r.text, r.text[:300])
        check("…listing only users with a PIN", "Pinuser" in r.text and "Nopin" not in r.text and "Owner" not in r.text)
        check("…a numeric PIN field with no autofill", 'inputmode="numeric"' in r.text and 'name="pin"' in r.text
              and 'autocomplete="off"' in r.text and "one-time-code" not in r.text)
        check("…and a way back to the password", 'href="/admin?pw=1"' in r.text)
        r = b.get("/admin?pw=1")
        check("…which shows the password form", 'action="/admin/login"' in r.text and 'href="/admin"' in r.text)
        r = b.post("/admin/login/pin", data={"user_id": uid, "pin": "2468"})
        eq("the right PIN signs in", (r.status_code, r.headers["location"]), (303, "/admin"))
        attrs = cookie_attrs(r, "relay_admin")
        eq("…for 12 hours", max_age(attrs), 12 * 3600)
        check("…HttpOnly, SameSite=Strict", "httponly" in attrs and "samesite=strict" in attrs)
        eq("…as that user", b.get("/api/admin/me").json()["user"]["username"], "pinuser")
        eq("…with the operator's permissions", b.get("/api/admin/users").status_code, 403)

        eq("an operator cannot revoke a device", operator.delete(f"/api/admin/trusted-devices/{dev['id']}").status_code, 403)

    with section("API tokens"):
        r = operator.post("/api/admin/me/tokens", json={"name": "script"})
        eq("an operator cannot make a token", (r.status_code, detail(r)), (403, "Not allowed"))
        eq("…nor list their own", operator.get("/api/admin/me/tokens").status_code, 403)
        r = admin.get("/api/admin/me/tokens")
        eq("an admin lists their tokens, with the expiry choices",
           (r.status_code, r.json()["tokens"], r.json()["expiry_days"], r.json()["default_days"]), (200, [], [30, 90, 365, None], 90))
        r = admin.post("/api/admin/me/tokens", json={"name": "Stream Deck"})
        eq("an admin makes one", r.status_code, 200)
        secret, tok = r.json()["secret"], r.json()["token"]
        check("the secret has the relay_ prefix", secret.startswith("relay_") and len(secret) > 40)
        eq("…and is not cached", r.headers.get("cache-control"), "no-store")
        eq("it is named, hinted and expires in 90 days by default",
           (tok["name"], secret.startswith("relay_" + tok["hint"]), len(tok["hint"]), tok["expires"] is not None),
           ("Stream Deck", True, 6, True))
        check("the listing never carries the secret", secret not in json.dumps(admin.get("/api/admin/me/tokens").json()))
        for bad_body, key in (({"name": ""}, "bad_token_name"), ({"name": "x" * 81}, "bad_token_name"),
                              ({"name": "x", "days": 7}, "bad_expiry"), ({"name": "x", "days": True}, "bad_expiry"),
                              ({"name": "x", "days": "30"}, "bad_expiry")):
            r = admin.post("/api/admin/me/tokens", json=bad_body)
            eq("refused: " + key, (r.status_code, detail(r)), (400, MSG[key]))
        r = admin.post("/api/admin/me/tokens", json={"name": "forever", "days": None})
        eq("a token may never expire", (r.status_code, r.json()["token"]["expires"]), (200, None))
        forever = r.json()

        def bearer(s: str, url: str | None = None):
            return relay.client(url, headers={"Authorization": "Bearer " + s})

        t = bearer(secret)
        r = t.get("/api/admin/me")
        eq("a token acts as its user", (r.status_code, r.json()["user"]["username"]), (200, "admin"))
        barred = {"connections.manage", "helpers.manage", "spare.manage", "users.view", "users.manage", "credentials.manage", "tokens.own",
                  "tokens.manage", "audit.view"}
        eq("…with its role's permissions less the barred ones", r.json()["permissions"],
           sorted(p for p in admin.get("/api/admin/me").json()["permissions"] if p not in barred))
        eq("it reads status", t.get("/api/admin/status").status_code, 200)
        eq("it may do what the role may", t.post("/api/admin/config", json={"history_lines": 77}).status_code, 200)
        eq("…and not more", t.post("/api/admin/config", json={"openai_api_key": "sk-x"}).status_code, 403)
        for m, p in (("GET", "/api/admin/users"), ("POST", "/api/admin/users"), ("GET", "/api/admin/trusted-devices"),
                     ("POST", "/api/admin/me/tokens"), ("GET", "/api/admin/me/tokens"),
                     ("DELETE", f"/api/admin/me/tokens/{tok['id']}"), ("POST", "/api/admin/me/password"),
                     ("POST", "/api/admin/me/pin"), ("DELETE", "/api/admin/me/pin"),
                     ("POST", f"/api/admin/users/{tok['user_id']}/password"), ("GET", "/api/admin/audit")):
            r = t.request(m, p, json={} if m != "GET" else None)
            eq(f"a token cannot {m} {p}", (r.status_code, detail(r)), (403, "Not allowed"))
        eq("…so the token still exists", len(admin.get("/api/admin/me/tokens").json()["tokens"]), 2)

        # Fixed labels: nothing derived from a token reaches print (CodeQL's clear-text logging rule).
        for label, header in (("unknown", "Bearer relay_nope"), ("altered", "Bearer " + secret + "x"), ("empty", "Bearer"),
                              ("not Bearer", "Basic " + secret), ("no prefix", "Bearer nope")):
            r = relay.client(headers={"Authorization": header}).get("/api/admin/me")
            eq("a bad Authorization header is a 401: " + label, r.status_code, 401)
        both = relay.client(cookies=dict(owner.cookies), headers={"Authorization": "Bearer relay_nope"})
        eq("a bad token never falls back to the cookie", both.get("/api/admin/me").status_code, 401)
        eq("a token is useless on the viewer port", bearer(secret, relay.viewer_url).get("/api/admin/me").status_code, 404)
        check("a token does not open the admin page", 'action="/admin/login"' in bearer(secret).get("/admin").text)

        r = owner.get("/api/admin/tokens")
        eq("an owner sees everyone's tokens", (r.status_code, sorted(x["name"] for x in r.json()["tokens"])), (200, ["Stream Deck", "forever"]))
        check("…with who holds each and no secret", r.json()["tokens"][0]["username"] == "admin" and secret not in r.text)
        eq("an admin cannot see everyone's", admin.get("/api/admin/tokens").status_code, 403)
        eq("an admin cannot revoke through the owners' route", admin.delete(f"/api/admin/tokens/{tok['id']}").status_code, 403)
        own = owner.post("/api/admin/me/tokens", json={"name": "owner's"}).json()
        eq("an admin cannot revoke an owner's token as their own", admin.delete(f"/api/admin/me/tokens/{own['token']['id']}").status_code, 404)
        eq("an owner cannot revoke another's token as their own", owner.delete(f"/api/admin/me/tokens/{tok['id']}").status_code, 404)

        uid_admin = tok["user_id"]
        eq("turning the user off", owner.put(f"/api/admin/users/{uid_admin}", json={"disabled": True}).status_code, 200)
        eq("…stops their token at once", t.get("/api/admin/me").status_code, 401)
        eq("turning them back on", owner.put(f"/api/admin/users/{uid_admin}", json={"disabled": False}).status_code, 200)
        eq("…brings it back", t.get("/api/admin/me").status_code, 200)
        admin = relay.user("admin")                       # turning off ended the admin's sessions
        r = admin.delete(f"/api/admin/me/tokens/{tok['id']}")
        eq("the user revokes their own", (r.status_code, r.json()), (200, {"ok": True}))
        eq("…and it stops at once", t.get("/api/admin/me").status_code, 401)
        eq("revoking it again is a 404", admin.delete(f"/api/admin/me/tokens/{tok['id']}").status_code, 404)
        eq("an owner revokes someone else's", owner.delete(f"/api/admin/tokens/{forever['token']['id']}").status_code, 200)
        eq("…which stops too", bearer(forever["secret"]).get("/api/admin/me").status_code, 401)
        eq("an owner revokes their own through the owners' route", owner.delete(f"/api/admin/tokens/{own['token']['id']}").status_code, 200)

        kept = admin.post("/api/admin/me/tokens", json={"name": "kept"}).json()
        eq("an owner resets the admin's password", owner.post(f"/api/admin/users/{uid_admin}/password", json={"password": "reset reset 3"}).status_code, 200)
        r = bearer(kept["secret"]).get("/api/admin/status")
        eq("…their token waits for the password change", (r.status_code, detail(r)), (403, "password_change_required"))
        fresh_admin = relay.anonymous()
        login(fresh_admin, "admin", "reset reset 3")
        fresh_admin.post("/api/admin/me/password", json={"current": "reset reset 3", "new": PASSWORD})
        eq("…and works again after it", bearer(kept["secret"]).get("/api/admin/status").status_code, 200)
        eq("moving the user below admin", owner.put(f"/api/admin/users/{uid_admin}", json={"role": "operator"}).status_code, 200)
        eq("…deletes their tokens", bearer(kept["secret"]).get("/api/admin/me").status_code, 401)
        owner.put(f"/api/admin/users/{uid_admin}", json={"role": "admin"})
        admin = relay.anonymous()
        login(admin, "admin")
        for i in range(TOKENS_PER_USER):
            admin.post("/api/admin/me/tokens", json={"name": f"n{i}"})
        r = admin.post("/api/admin/me/tokens", json={"name": "one too many"})
        eq("a user's tokens are capped", (r.status_code, detail(r)), (400, MSG["too_many_tokens"]))

    with section("the viewer port reaches none of it"):
        v = relay.viewer(cookies=dict(owner.cookies))
        v.cookies.set("relay_device", trusted_token)
        paths = [("GET", "/admin"), ("GET", "/admin?pw=1"), ("GET", "/admin/flash"), ("POST", "/admin/login"),
                 ("POST", "/admin/login/pin"), ("POST", "/admin/setup"), ("POST", "/admin/password"), ("POST", "/admin/logout"),
                 ("GET", "/api/admin/me"), ("GET", "/api/admin/users"), ("POST", "/api/admin/users"),
                 ("GET", "/api/admin/trusted-devices"), ("POST", "/api/admin/trusted-devices"),
                 ("POST", "/api/admin/me/password"), ("POST", "/api/admin/me/pin"), ("DELETE", "/api/admin/me/pin"),
                 ("GET", "/api/admin/state"), ("POST", "/api/admin/config")]
        bad = []
        for m, p in paths:
            code = v.request(m, p, json={} if m != "GET" else None).status_code
            if code != 404:
                bad.append((m, p, code))
        check("with an owner's cookie, every admin page and route is 404 on the viewer port", not bad, bad)
        eq("signing in on the viewer port is impossible", login(relay.viewer(), "owner").status_code, 404)

    with section("revoking a device and wrong PINs (last: wrong PINs count as failed sign-ins)"):
        b = browser()
        eq("PIN sign-in again", b.post("/admin/login/pin", data={"user_id": uid, "pin": "2468"}).status_code, 303)
        eq("…works", b.get("/api/admin/me").status_code, 200)
        r = admin.delete(f"/api/admin/trusted-devices/{dev['id']}")
        eq("an admin revokes it", (r.status_code, r.json()), (200, {"ok": True}))
        eq("…its PIN session is dead on the next request", b.get("/api/admin/me").status_code, 401)
        eq("…password sessions are not", pin_c.get("/api/admin/me").status_code, 200)
        r = browser().post("/admin/login/pin", data={"user_id": uid, "pin": "2468"})
        eq("…and the browser's PIN no longer signs in", (r.status_code, MSG["no_device"] in r.text), (401, True))
        eq("revoking it again is a 404", admin.delete(f"/api/admin/trusted-devices/{dev['id']}").status_code, 404)
        eq("an admin's password reset clears the PIN",
           admin.post(f"/api/admin/users/{uid}/password", json={"password": "reset reset 2"}).status_code, 200)
        eq("…so the PIN is gone", relay.anonymous().post("/admin/login/pin", data={"user_id": uid, "pin": "2468"}).status_code, 401)

        # Five wrong PINs clear it.
        pin_c = relay.anonymous()
        login(pin_c, "pinuser", "reset reset 2")            # the reset password is temporary: change it first
        pin_c.post("/api/admin/me/password", json={"current": "reset reset 2", "new": PASSWORD})
        eq("a PIN is set again", pin_c.post("/api/admin/me/pin", json={"password": PASSWORD, "pin": "2468"}).status_code, 200)
        eq("a trusted device is made again", admin.post("/api/admin/trusted-devices", json={"name": "Booth iPad 2"}).status_code, 200)
        trusted_token = admin.cookies.get("relay_device")
        b2 = browser()
        r = b2.post("/admin/login/pin", data={"user_id": uid, "pin": "0000"})
        eq("a wrong PIN is refused", (r.status_code, MSG["wrong_pin"] in r.text), (401, True))
        check("…and the picker keeps the user selected", f'value="{uid}" selected' in r.text)
        for _ in range(3):
            b2.post("/admin/login/pin", data={"user_id": uid, "pin": "9999"})
        b2.post("/admin/login/pin", data={"user_id": uid, "pin": "9999"})
        eq("five wrong PINs clear it", pin_c.get("/api/admin/me").json()["pin_set"], False)
        check("…and the picker no longer lists them", "Pinuser" not in browser().get("/admin").text)

done()
