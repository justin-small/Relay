"""Signage routes' edges (the Rust signage module, #660) over HTTP against the running servers (#663): an id that is not a
number is a 404 on every route that takes one, the player's small posts refuse bad bodies, a screen's state and page
answer, and a deleted screen's event stream says "gone".

The black-box half of tests/test_signage_routes.py. The database-down checks, the moved heartbeat clock and the board
widgets read the app's own store and stay there, and in native/modules/signage's tests, until the app is removed (#665).

Run: .venv/bin/python tests/test_signage_live.py
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

INT_ROUTES = [
    ("PUT", "/api/admin/signage/slots/x", {}), ("DELETE", "/api/admin/signage/slots/x", None),
    ("PATCH", "/api/admin/signage/playlists/x", {"name": "y"}),
    ("POST", "/api/admin/signage/playlists/x/duplicate", {}),
    ("DELETE", "/api/admin/signage/playlists/x", None), ("PUT", "/api/admin/signage/playlists/x/items", {"items": []}),
    ("PUT", "/api/admin/signage/groups/x", {"name": "y"}), ("DELETE", "/api/admin/signage/groups/x", None),
    ("PUT", "/api/admin/signage/screens/x", {"name": "y"}), ("DELETE", "/api/admin/signage/screens/x", None),
    ("PUT", "/api/admin/signage/override", {"playlist_id": "x", "until": "cleared", "target": "screen"}),
]

with Live(config={"modules": {"signage": {"enabled": False}}}) as relay:
    admin = relay.owner()
    eq("the Owner switches the module on", admin.post("/api/admin/modules/signage", json={"enabled": True}).status_code, 200)
    relay.restart_server()  # the switch route is still the app's; the Rust server reads the saved switch when it starts
    admin = relay.owner()
    public = relay.client(relay.module_url("signage"), timeout=5)

    playlist = admin.post("/api/admin/signage/playlists", json={"name": "Lobby"}).json()
    screen = admin.post("/api/admin/signage/screens", json={"name": "Lobby", "slug": "lobby", "playlist_id": playlist["id"]}).json()

    with section("ids that are not numbers"):
        for method, path, body in INT_ROUTES:
            r = admin.request(method, path, json=body) if body is not None else admin.request(method, path)
            eq(f"{method} {path}: not found", r.status_code, 404)

    with section("the player's posts"):
        eq("now: a body that is not JSON is a 400", public.post("/signage/_/now/lobby", content=b"{not json").status_code, 400)
        eq("now: an unknown screen is a 404", public.post("/signage/_/now/nope", json={}).status_code, 404)
        eq("now: a good report", public.post("/signage/_/now/lobby", json={"item": 3, "label": "Welcome"}).json(), {"ok": True})
        listed = next(s for s in admin.get("/api/admin/signage").json()["screens"] if s["slug"] == "lobby")
        eq("…is what the admin sees playing", (listed.get("now") or {}).get("label"), "Welcome")
        eq("now: a non-number item and label are ignored, not refused",
           public.post("/signage/_/now/lobby", json={"item": "3", "label": 7}).status_code, 200)
        eq("done: a body that is not JSON is a 400", public.post("/signage/_/done/lobby", content=b"nope").status_code, 400)
        eq("done: true is not a push id", public.post("/signage/_/done/lobby", json={"id": True}).json(), {"ok": True})
        eq("done: a push id is accepted", public.post("/signage/_/done/lobby", json={"id": 9}).status_code, 200)
        eq("media that does not exist", public.get("/signage/_/media/nope.png").status_code, 404)
        eq("the player script is served, not cached for long",
           public.get("/signage/_/player.js").headers.get("cache-control"), "no-cache")

    with section("a screen's state and page"):
        state = public.get("/signage/_/state/lobby")
        eq("the state answers", state.status_code, 200)
        check("it is the screen's whole state", "takeover" in state.json(), state.text[:200])
        eq("the page answers", public.get("/signage/lobby").status_code, 200)
        eq("an unknown screen's state is a 404", public.get("/signage/_/state/nope").status_code, 404)

    with section("a screen's event stream"):
        eq("an unknown screen has no stream", public.get("/signage/_/events/nope").status_code, 404)
        with public.stream("GET", "/signage/_/events/lobby") as stream:
            frames = []
            for line in stream.iter_lines():
                if line.startswith("data: "):
                    frames.append(json.loads(line[len("data: "):]))
                    break
        check("the first frame is the screen's whole state", frames and "takeover" in frames[0], frames)

        with public.stream("GET", "/signage/_/events/lobby") as stream:
            lines = stream.iter_lines()
            next(line for line in lines if line.startswith("data: "))
            admin.delete(f"/api/admin/signage/screens/{screen['id']}")
            gone = next(line for line in lines if line.startswith("data: "))
        eq("a deleted screen is told it is gone", json.loads(gone[len("data: "):]).get("gone"), True)

done()
