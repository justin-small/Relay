"""The live-server harness (#663): it starts `relay-server` on throwaway ports and a test drives it over HTTP.

It checks the harness itself (the clients, the sign-in, the accounts, a restart) and a few routes.

Run: .venv/bin/python tests/test_live_server.py
"""
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

with Live(config={"modules": {"crew": {"enabled": True}}}) as relay:
    with section("the viewer port and the panel answer through the real sockets"):
        eq("the viewer port is up", relay.viewer().get("/healthz").status_code, 200)
        signed_out = relay.anonymous().get("/api/admin/me")
        eq("the panel refuses a signed-out request to the API", signed_out.status_code, 401)
        check("and a signed-out page is the sign-in form", "password" in relay.anonymous().get("/admin").text.lower())

    with section("a viewer address and a view's path make a working link (#1211)"):
        urls = relay.owner().get("/api/admin/urls").json()["urls"]
        eq("the panel's first load gives the same ones", relay.owner().get("/api/admin/state").json()["urls"], urls)
        check("there is one for this computer", any("127.0.0.1" in u for u in urls), urls)
        eq("each ends with a slash, so a path can follow it", [u for u in urls if not u.endswith("/")], [])
        here = next(u for u in urls if "127.0.0.1" in u)
        for path in ("", "translation", "transcription", "both", "overlay"):     # as admin.js joins them; "" is the chooser
            eq(f"{path or 'the chooser'} opens", relay.anonymous().get(here + path).status_code, 200)

    with section("an Owner, an Operator and a Viewer sign in as they do in a browser"):
        owner = relay.owner()
        eq("the Owner is signed in", owner.get("/api/admin/me").json()["user"]["role"], "owner")
        eq("the panel page opens for the Owner", owner.get("/admin").status_code, 200)
        operator = relay.user("operator")
        eq("the Operator's role", operator.get("/api/admin/me").json()["user"]["role"], "operator")
        viewer = relay.user("viewer")
        eq("the Viewer's role", viewer.get("/api/admin/me").json()["user"]["role"], "viewer")
        eq("the Viewer may not list accounts", viewer.get("/api/admin/users").status_code, 403)
        eq("the Owner may", owner.get("/api/admin/users").status_code, 200)
        eq("a second call for the same account does not make it twice", relay.user("operator").get("/api/admin/me").status_code, 200)

    with section("a module's own port is found from the plan"):
        port = relay.listener_port("crew")
        check("the crew module has a port of its own", port is not None, port)
        eq("and its join page loads", relay.client(relay.module_url("crew")).get("/crew-join").status_code, 200)

    with section("the Rust server can be restarted under a running app"):
        relay.restart_server()
        eq("the viewer port answers again", relay.viewer().get("/healthz").status_code, 200)
        eq("and the Owner's session lasts", owner.get("/api/admin/me").status_code, 200)

done()
