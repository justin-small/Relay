"""The crew web app (#226) over HTTP against the running servers (#663): the page is for a signed-in crew account and only
on the HTTPS port, it installs (manifest and service worker), and its plan and settings follow permissions.

The black-box half of tests/test_crew.py, with the Rust Crew module (`RELAY_RUST_CREW`, #683). The checks that read the
Python module registry (another module's tab, the validator) stay in tests/test_crew.py until the app is removed (#665).

Run: .venv/bin/python tests/test_crew_live.py
"""
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from app.modules.crew.resources import DEFAULT_EMBED_HOSTS as HOSTS  # noqa: E402

DEFAULTS = {"name": "Relay crew", "show_plan": True, "geofence": None, "embed_hosts": HOSTS, "join_port": 8095}

with Live(config={"modules": {"crew": {"enabled": False}}}, env={"RELAY_RUST_CREW": "1"}) as relay:
    admin = relay.owner()
    member = relay.user("member", "crew1")
    anon = relay.anonymous()
    viewer_port = relay.viewer()

    with section("off"):
        eq("off: the page is gone", admin.get("/crew").status_code, 404)
        eq("off: the manifest is gone", anon.get("/crew/_/manifest.webmanifest").status_code, 404)
        eq("off: not on the home page", 'href="/crew"' in member.get("/home").text, False)

    r = admin.post("/api/admin/modules/crew", json={"enabled": True})
    eq("the Owner switches the module on", r.status_code, 200)
    # The switch route is still the app's, which the Rust server is not told about while running; it reads the saved
    # switch when it starts. Restart it (core's module routes are not ported yet).
    relay.restart_server()
    admin, member, anon = relay.owner(), relay.user("member", "crew1"), relay.anonymous()

    with section("the page"):
        eq("a member sees it linked on the home page", 'href="/crew"' in member.get("/home").text, True)
        r = member.get("/crew")
        eq("a member opens the page", (r.status_code, "Relay crew" in r.text, 'rel="manifest"' in r.text), (200, True, True))
        eq("it is never stored", r.headers.get("cache-control"), "no-store")
        r = anon.get("/crew")
        eq("signed out gets the sign-in form", (r.status_code, "password" in r.text.lower(), "Relay crew" in r.text), (200, True, False))
        for path in ("/crew", "/crew/api/plan", "/crew/_/manifest.webmanifest", "/crew/_/sw.js"):
            eq(f"the viewer port refuses {path}", viewer_port.get(path).status_code, 404)

    with section("installable"):
        r = anon.get("/crew/_/manifest.webmanifest")
        m = r.json()
        eq("the manifest needs no sign-in", (r.status_code, r.headers["content-type"].split(";")[0]), (200, "application/manifest+json"))
        eq("it scopes to the page and installs standalone", (m["start_url"], m["scope"], m["display"], m["name"]),
           ("/crew", "/crew", "standalone", "Relay crew"))
        eq("it has the icons an install needs", sorted(i["sizes"] for i in m["icons"]), ["192x192", "512x512", "512x512"])
        r = anon.get("/crew/_/sw.js")
        eq("the service worker is widened to the page",
           (r.status_code, r.headers["service-worker-allowed"], r.headers["content-type"].split(";")[0]), (200, "/crew", "text/javascript"))
        eq("it keeps only its own files and falls back to the offline page",
           ("SHELL.indexOf(url.pathname)" in r.text, "caches.match(OFFLINE)" in r.text), (True, True))
        eq("the offline page needs no sign-in", anon.get("/crew/_/offline").status_code, 200)

    with section("the plan"):
        eq("a member reads the plan route", member.get("/crew/api/plan").json(), {"available": False, "plan": None})
        eq("signed out is refused", anon.get("/crew/api/plan").status_code, 401)

    with section("settings"):
        eq("a member may not read the setup", member.get("/api/admin/crew").status_code, 403)
        eq("an admin reads it", admin.get("/api/admin/crew").json(), DEFAULTS)
        eq("an empty name is refused", admin.post("/api/admin/crew", json={"name": " ", "show_plan": True}).status_code, 400)
        eq("a non-boolean is refused", admin.post("/api/admin/crew", json={"name": "A", "show_plan": "yes"}).status_code, 400)
        r = admin.post("/api/admin/crew", json={"name": "Booth crew", "show_plan": False})
        eq("saved", (r.status_code, r.json()), (200, {**DEFAULTS, "name": "Booth crew", "show_plan": False}))
        eq("the manifest follows the name", anon.get("/crew/_/manifest.webmanifest").json()["name"], "Booth crew")
        page = member.get("/crew").text
        check("the page follows it", "Booth crew" in page and 'id="crPlan"' not in page)
        r = admin.post("/api/admin/crew", json={"name": "  A   very long name that goes on and on ", "show_plan": "x"})
        eq("a hand edit is refused, not saved", r.status_code, 400)

done()
