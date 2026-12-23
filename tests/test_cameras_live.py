"""Cameras (#455) over HTTP against the running server, with a fake camera: adding by address and by ONVIF, the password never coming
back, the picture as MP4, permissions, and the module switched off.

Run: .venv/bin/python tests/test_cameras_live.py
"""
from __future__ import annotations

import socket
import sys
import threading
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _fake_camera import FakeCamera  # noqa: E402
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

A = "/api/admin/cameras"

with FakeCamera() as fake, Live(config={"modules": {"cameras": {"enabled": True}, "signage": {"enabled": True}}}) as relay:
    admin = relay.owner()

    with section("adding a camera by its address"):
        eq("none yet", admin.get(A).json()["cameras"], [])
        r = admin.post(A, json={"name": "Door", "url": "rtsp://admin:pw@10.0.0.9/1"})
        eq("a password inside the address is refused", r.status_code, 400)
        r = admin.post(A, json={"name": "Door", "url": fake.url, "username": "admin", "password": "hunter2-not-shown"})
        eq("added", (r.status_code, [c["name"] for c in r.json()["cameras"]]), (200, ["Door"]))
        cam = r.json()["cameras"][0]
        check("the password is noted but never sent back", cam["has_password"] and "hunter2" not in r.text, r.text)
        check("nor kept in plain text", "hunter2" not in relay.config_path.read_text(encoding="utf-8"), "config.json")

    with section("watching"):
        with admin.stream("GET", f"/cameras/stream/{cam['id']}") as r:
            eq("video, with the codec the player needs", (r.status_code, r.headers["content-type"], r.headers["x-codec"][:5]),
               (200, "video/mp4", "avc1."))
            got = b""
            for chunk in r.iter_bytes():
                got += chunk
                if got.count(b"moof") >= 3:
                    break
        eq("an init segment, then pictures", (got[4:8], got.count(b"moof") >= 3), (b"ftyp", True))
        eq("the list says it is playing", admin.get(A).json()["cameras"][0]["detail"], "320x240 H.264")
        eq("an unknown camera", admin.get("/cameras/stream/nope").status_code, 503)

    with section("who may"):
        eq("signed out, no picture", relay.anonymous().get(f"/cameras/stream/{cam['id']}").status_code, 401)
        watcher = relay.user("viewer")
        eq("a viewer lists and cannot add", (watcher.get(A).status_code, watcher.post(A, json={"url": fake.url}).status_code), (200, 403))
        eq("never on the viewer port", relay.viewer().get(f"/cameras/stream/{cam['id']}").status_code, 404)

    with section("ONVIF"):
        r = admin.post(A + "/onvif", json={"address": fake.onvif, "name": "By ONVIF"})
        eq("added with the address the camera gave", (r.status_code, r.json()["cameras"][-1]["url"]), (200, fake.url))

    with section("the board tile's page"):
        r = admin.get(f"/cameras/view/{cam['id']}")
        eq("a page that plays it, framed only by Relay", (r.status_code, "frame-ancestors 'self'" in r.headers["content-security-policy"]),
           (200, True))
        eq("its player", admin.get("/cameras/player.js").status_code, 200)
        eq("signed out, no page", relay.anonymous().get(f"/cameras/view/{cam['id']}").status_code, 401)

    with section("share links"):
        outside = relay.client(f"http://127.0.0.1:{relay.listener_port('cameras')}")
        eq("off until made", admin.get(A + "/shares").json()["links"], {})
        r = admin.put(f"{A}/{cam['id']}/share")
        eq("made", (r.status_code, r.json()["cameras"][0]["shared"]), (200, True))
        link = admin.get(A + "/shares").json()["links"][cam["id"]]
        check("the list never carries the link", link.rsplit("/", 1)[1] not in admin.get(A).text, "leaked")
        eq("a viewer does not get the links", watcher.get(A + "/shares").status_code, 403)
        r = outside.get(link)
        eq("the page, with no sign-in, to be framed anywhere",
           (r.status_code, r.headers["referrer-policy"], "frame-ancestors *" in r.headers["content-security-policy"]), (200, "no-referrer", True))
        eq("its styles are served there too",
           [outside.get("/camera-share/" + f).status_code for f in ("tokens.css", "view.css", "player.js", "view.js")], [200] * 4)
        with outside.stream("GET", link + "/stream") as s:
            first = next(s.iter_bytes())
        eq("and the picture", (s.status_code, first[4:8]), (200, b"ftyp"))
        eq("a guess", outside.get("/camera-share/" + "0" * 32).status_code, 404)
        eq("not through Remote access", outside.get(link, headers={"cf-ray": "x"}).status_code, 404)
        eq("nothing else on that port", outside.get(A).status_code, 404)

    with section("on signage"):
        r = admin.get("/api/admin/signage/sources/camera")
        check("offered once it has a link", cam["id"] in r.text, f"{r.status_code} {r.text[:600]}")
        playlist = admin.post("/api/admin/signage/playlists", json={"name": "Lobby"}).json()
        admin.put(f"/api/admin/signage/playlists/{playlist['id']}/items", json={"items": [{"source": "camera", "ref": cam["id"]}]})
        admin.post("/api/admin/signage/screens", json={"name": "Lobby", "slug": "lobby", "playlist_id": playlist["id"]})
        screens = relay.client(f"http://127.0.0.1:{relay.listener_port('signage')}")
        item = screens.get("/signage/_/state/lobby").json()["items"][0]
        eq("the screen is sent the share page and its port", (item["type"], item["url"], item.get("port")),
           ("page", link, relay.listener_port("cameras")))
        policy = screens.get("/signage/lobby").headers.get("content-security-policy", "")
        check("a screen may frame the share port", "frame-src 'self' http: https:;" in policy, policy)
        eq("off again", (admin.delete(f"{A}/{cam['id']}/share").status_code, outside.get(link).status_code), (200, 404))

    with section("moves from the page are in the audit log"):
        visca = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        visca.bind(("127.0.0.1", 0))

        def take_commands():
            while True:
                try:
                    packet, caller = visca.recvfrom(64)
                except OSError:
                    return
                if packet[:2] == b"\x01\x00":
                    visca.sendto(b"\x01\x11\x00\x03" + packet[4:8] + b"\x90\x51\xff", caller)

        threading.Thread(target=take_commands, daemon=True).start()
        r = admin.post(A, json={"name": "PTZ", "url": fake.url, "ptz": "visca", "ptz_address": f"127.0.0.1:{visca.getsockname()[1]}",
                                "presets": [{"number": 1, "name": "Wide"}]})
        ptz = next(c for c in r.json()["cameras"] if c["name"] == "PTZ")
        r = admin.post(f"{A}/{ptz['id']}/ptz", json={"action": "recall", "preset": 1})
        eq("recalled", r.status_code, 200)
        entries = admin.get("/api/admin/audit").json()["entries"]
        check("the recall is noted", any(e["action"] == "cameras.recall" for e in entries), str([e["action"] for e in entries]))
        admin.delete(f"{A}/{ptz['id']}")
        visca.close()

    with section("removing"):
        r = admin.delete(f"{A}/{cam['id']}")
        eq("gone", (r.status_code, [c["name"] for c in r.json()["cameras"]]), (200, ["By ONVIF"]))

done()
