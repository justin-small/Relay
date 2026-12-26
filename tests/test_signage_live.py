"""Signage routes' edges (the Rust signage module, #660) over HTTP against the running servers (#663): an id that is not a
number is a 404 on every route that takes one, the player's small posts refuse bad bodies, a screen's state and page
answer, a deleted screen's event stream says "gone", and the two board widgets draw what is taken over (with the board's
own layout script in Node, `tests/js/signage_board_widgets.mjs`, when Node is installed) and end it when pressed.

What a player is shown for each kind of content and schedule is the module's own test (`native/modules/signage/tests/signage.rs`).

Run: .venv/bin/python tests/test_signage_live.py
"""
from __future__ import annotations

import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
from contextlib import closing
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, tmpdir  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()
node = shutil.which("node")
WIDGETS = Path(__file__).resolve().parent / "js" / "signage_board_widgets.mjs"

INT_ROUTES = [
    ("PUT", "/api/admin/signage/slots/x", {}), ("DELETE", "/api/admin/signage/slots/x", None),
    ("PATCH", "/api/admin/signage/playlists/x", {"name": "y"}),
    ("POST", "/api/admin/signage/playlists/x/duplicate", {}),
    ("DELETE", "/api/admin/signage/playlists/x", None), ("PUT", "/api/admin/signage/playlists/x/items", {"items": []}),
    ("PUT", "/api/admin/signage/groups/x", {"name": "y"}), ("DELETE", "/api/admin/signage/groups/x", None),
    ("PUT", "/api/admin/signage/screens/x", {"name": "y"}), ("DELETE", "/api/admin/signage/screens/x", None),
    ("PUT", "/api/admin/signage/devices/x", {"name": "y"}), ("DELETE", "/api/admin/signage/devices/x", None),
    ("PUT", "/api/admin/signage/override", {"playlist_id": "x", "until": "cleared", "target": "screen"}),
]

# On from the start: the players' own port is opened only when Relay starts (a module switched on later says so in the admin's notices).
with Live(config={"modules": {"signage": {"enabled": True}}}) as relay:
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
        shows = public.get("/signage/lobby").headers.get("content-security-policy", "")
        check("the page may show other sites, and check that it reaches them",
              "frame-src 'self' http: https:;" in shows and "connect-src 'self' http: https:;" in shows, shows)
        for view in ("/screen?stream=translation", "/screen?rundown=full"):
            live = relay.viewer().get(view).headers
            check(f"{view} may be framed by a page on another of Relay's ports", "x-frame-options" not in live and
                  live.get("content-security-policy", "").endswith("frame-ancestors 'self' 127.0.0.1:*"), dict(live))

    with section("a device running the signage app"):
        hello = {"key": "5a" * 16, "name": "Lobby TV"}
        code = public.post("/signage/_/device", json=hello).json()["code"]
        eq("someone who may not manage signage cannot add it",
           relay.user("viewer").post("/api/admin/signage/devices", json={"code": code, "screen_id": screen["id"]}).status_code, 403)
        eq("the Owner adds it by its code",
           admin.post("/api/admin/signage/devices", json={"code": code, "screen_id": screen["id"]}).status_code, 200)
        eq("it is told its screen", public.post("/signage/_/device", json=hello).json().get("path"), "/signage/lobby")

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

        # A quiet stream says an event the player can hear (a comment would not reach it) well inside its 45 seconds.
        admin.post("/api/admin/signage/screens", json={"name": "Quiet", "slug": "quiet", "playlist_id": playlist["id"]})
        with relay.client(relay.module_url("signage"), timeout=30).stream("GET", "/signage/_/events/quiet") as stream:
            eq("a quiet stream pings", next((line for line in stream.iter_lines() if line.startswith("event: ")), ""), "event: ping")

    board_items = [{"id": "t", "type": "signage.takeovers", "x": 0, "y": 0, "w": 4, "h": 2},
                   {"id": "r", "type": "signage.return", "x": 4, "y": 0, "w": 3, "h": 1}]
    made = admin.post("/api/admin/boards", json={"name": "Booth", "pages": [{"id": "p1", "name": "Page 1", "items": board_items}]})
    board = f"/board/{made.json().get('saved')}"

    def shown() -> dict:
        """What a board screen draws: the items the board page embeds, fed its own data answer."""
        page = admin.get(board).text
        embedded = json.loads(re.search(r'<script id="boardData" type="application/json">(.*?)</script>', page, re.S).group(1))
        answer = Path(tmpdir()) / "board.json"
        answer.write_text(json.dumps({"items": embedded["board"]["pages"][0]["items"],
                                      "data": admin.get(f"{board}/_/data").json()["items"]}), encoding="utf-8")
        ran = subprocess.run([node, str(WIDGETS)], env={**os.environ, "RELAY_BOARD_ANSWER": str(answer)},
                             capture_output=True, text=True, timeout=60)
        check("the board's script drew them", ran.returncode == 0, ran.stderr[-3000:])
        return json.loads(ran.stdout or "{}")

    with section("the board widgets"):
        eq("the board is made", made.status_code, 200)
        if node:
            idle = shown()
            eq("nothing taken over: the list says so", idle["t"]["rows"], [["Every screen is playing its playlist", False]])
            eq("…and the button, given no label of its own, is named and not lit", idle["r"], {"text": "Return signage to playlist", "lit": False})
            group = admin.post("/api/admin/signage/groups", json={"name": "Foyer"}).json()
            for target in ({"target": "group", "target_id": group["id"]}, {"target": "all"}):
                eq(f"live captions on {target['target']}",
                   admin.put("/api/admin/signage/takeover", json={"kind": "live", "view": "captions", **target}).status_code, 200)
            taken = shown()
            eq("each takeover is a marked row naming what it covers", sorted(taken["t"]["rows"]),
               [["All screens: Live captions (translation)", True], ["Group Foyer: Live captions (translation)", True]])
            eq("…and the button is lit", taken["r"]["lit"], True)
            refused = relay.viewer().post(f"{board}/_/press/r", json={})
            eq("someone who may not manage signage cannot press it", refused.status_code, 403)
            eq("…and the takeovers stand", len(admin.get("/api/admin/signage").json()["takeovers"]), 2)
            eq("the Owner presses it", admin.post(f"{board}/_/press/r", json={}).json(), {"ok": True})
            after = shown()
            eq("every takeover is ended", admin.get("/api/admin/signage").json()["takeovers"], [])
            eq("…and the board says so again", (after["t"], after["r"]), (idle["t"], idle["r"]))

    with section("switched off"):
        eq("the Owner switches it off", admin.post("/api/admin/modules/signage", json={"enabled": False}).status_code, 200)
        eq("the admin routes and the players' pages are gone at once",
           (admin.get("/api/admin/signage").status_code, public.get("/signage/_/state/lobby").status_code), (404, 404))
        eq("…and its board widgets are sent nothing", admin.get(f"{board}/_/data").json()["items"], {})
        eq("on again, both answer at once",(admin.post("/api/admin/modules/signage", json={"enabled": True}).status_code,
                                            admin.get("/api/admin/signage").status_code, public.get("/signage/_/player.js").status_code), (200, 200, 200))

    with section("a broken database (last: the screens are gone for good)"):
        with closing(sqlite3.connect(next(Path(relay.home).rglob("relay.db")))) as db, db:
            tables = [t for (t,) in db.execute("select name from sqlite_master where type = 'table' and name like 'signage%screens'")]
            eq("there is one table of screens", len(tables), 1)
            db.execute(f"alter table {tables[0]} rename to screens_gone")
        answers = [public.get("/signage/_/state/lobby"), admin.get("/api/admin/signage")]
        check("the player and the admin are told it failed", all(r.status_code >= 500 for r in answers), [r.status_code for r in answers])
        check("without the database's own words", not any(w in r.text.lower() for r in answers for w in ("sql", "no such table", "screens_gone")),
              [r.text[:200] for r in answers])

done()
