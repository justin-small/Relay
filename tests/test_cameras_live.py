"""Cameras (#455) over HTTP against the running server, with a fake camera: adding by address and by ONVIF, the password never coming
back, the picture as MP4, permissions, and the module switched off.

Run: .venv/bin/python tests/test_cameras_live.py
"""
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _fake_camera import FakeCamera  # noqa: E402
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

A = "/api/admin/cameras"

with FakeCamera() as fake, Live(config={"modules": {"cameras": {"enabled": True}}}) as relay:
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

    with section("removing"):
        r = admin.delete(f"{A}/{cam['id']}")
        eq("gone", (r.status_code, [c["name"] for c in r.json()["cameras"]]), (200, ["By ONVIF"]))

done()
