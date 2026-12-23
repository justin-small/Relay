"""The Videohub's side panel is drawn from what the server really sends once a preset is saved (DESK-16): a Videohub of this
test's on a real socket, the running server, and the page script in Node (`tests/js/blackmagic_hub_page.mjs`).

Run: .venv/bin/python tests/test_blackmagic_hub_page.py
"""
from __future__ import annotations

import json
import os
import shutil
import socket
import subprocess
import sys
import threading
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, skip, tmpdir, wait_for  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

node = shutil.which("node")
if not node:
    skip("Node is not installed")
skip_without_server()

B = "/api/admin/blackmagic"
SCRIPT = Path(__file__).resolve().parent / "js" / "blackmagic_hub_page.mjs"
BLOCKS = [
    ("PROTOCOL PREAMBLE", ["Version: 2.8"]),
    ("VIDEOHUB DEVICE", ["Device present: true", "Model name: Blackmagic Smart Videohub 20 x 20", "Video inputs: 3", "Video outputs: 3"]),
    ("INPUT LABELS", ["0 Camera 1", "1 Camera 2", "2 Slides"]),
    ("OUTPUT LABELS", ["0 Main", "1 Overflow", "2 Stream"]),
    ("VIDEO OUTPUT LOCKS", ["0 U", "1 U", "2 U"]),
    ("VIDEO OUTPUT ROUTING", ["0 0", "1 1", "2 2"]),
    ("END PRELUDE", []),
]
PRELUDE = "".join(f"{head}:\n" + "".join(f"{row}\n" for row in rows) + "\n" for head, rows in BLOCKS).encode()


def serve(connection: socket.socket) -> None:
    with connection:
        connection.sendall(PRELUDE)
        while got := connection.recv(4096):  # its pings are answered; nothing here is asked to change
            connection.sendall(b"ACK\n\n" * got.count(b"\n\n"))


def accept(listener: socket.socket) -> None:
    while True:
        try:
            connection, _ = listener.accept()
        except OSError:
            return
        threading.Thread(target=serve, args=(connection,), daemon=True).start()


with socket.create_server(("127.0.0.1", 0)) as listener, Live(config={"modules": {"blackmagic": {"enabled": True}}}) as relay:
    threading.Thread(target=accept, args=(listener,), daemon=True).start()
    admin = relay.owner()

    def hub() -> dict:
        return next(iter(admin.get(B).json()["devices"]), {})

    with section("a preset saved on a connected Videohub"):
        added = admin.post(B + "/devices", json={"kind": "videohub", "name": "Router", "host": "127.0.0.1", "port": listener.getsockname()[1]})
        eq("the router is added", added.status_code, 200)
        check("it connects and says what it routes", wait_for(lambda: hub().get("connected") and len(hub()["videohub"]["outputs"]) == 3), hub())
        saved = admin.post(B + "/videohub/presets", json={"device": hub()["id"], "name": "Sunday"})
        eq("the preset is saved", saved.status_code, 200)

    with section("the page drawn from that answer"):
        answer = Path(tmpdir()) / "blackmagic.json"
        answer.write_text(json.dumps(admin.get(B).json()), encoding="utf-8")
        ran = subprocess.run([node, str(SCRIPT)], env={**os.environ, "RELAY_HUB_ANSWER": str(answer)}, capture_output=True, text=True, timeout=60)
        check("the panel, with the preset", ran.returncode == 0 and ran.stdout.strip() == "drawn", ran.stderr[-3000:])

done()
