"""Alert events out (#219) over HTTP against the running servers (#663, #682): the OSC packet and the webhook body that really leave, the settings and
their refusals, the Companion state read, and the module switched on and off.

The black-box half of tests/test_alert_events.py, against the Rust module (`RELAY_RUST_SHOW`, the module is served with the Rust alerts). Nothing is
replaced: the webhook goes to a real HTTP server of this test's and the OSC message to a real UDP socket.

Run: .venv/bin/python tests/test_alert_events_live.py
"""
from __future__ import annotations

import json
import socket
import sys
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, wait_for  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

A = "/api/admin/alert-events"
hooks: list[dict] = []


class Hook(BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        hooks.append({"path": self.path, "type": self.headers.get("Content-Type"), "agent": self.headers.get("User-Agent"),
                      "body": json.loads(body)})
        self.send_response(200)
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"ok")

    def log_message(self, *args):
        pass


def pad(raw: bytes) -> bytes:
    raw += b"\0"
    return raw + b"\0" * (-len(raw) % 4)


def osc(address: str, *args: str) -> bytes:
    return pad(address.encode()) + pad(("," + "s" * len(args)).encode()) + b"".join(pad(a.encode()) for a in args)


server = HTTPServer(("127.0.0.1", 0), Hook)
threading.Thread(target=server.serve_forever, daemon=True).start()
udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
udp.bind(("127.0.0.1", 0))
udp.settimeout(5)   # allow-timeout: the harness's own wait for a packet that must arrive, not a sleep

try:
    with Live(config={"modules": {"alert_events": {"enabled": True}}}, env={"RELAY_RUST_SHOW": "1"}) as relay:
        admin = relay.owner()
        viewer = relay.viewer()

        with section("settings"):
            eq("defaults are off", {k: v for k, v in admin.get(A).json().items() if k in ("webhook", "osc")},
               {"webhook": {"enabled": False, "url": ""}, "osc": {"enabled": False, "host": "", "port": 8000}})
            eq("the events it sends", admin.get(A).json()["events"], ["alert.sent", "alert.acknowledged", "alert.ended", "message.sent"])
            for bad, words in (({"webhook": {"enabled": True, "url": ""}}, "webhook address"),
                               ({"webhook": {"url": "javascript:x"}}, "http://"),
                               ({"osc": {"enabled": True, "host": ""}}, "OSC address"),
                               ({"osc": {"host": "a b"}}, "OSC address"),
                               ({"osc": {"host": "h", "port": 0}}, "port")):
                r = admin.post(A, json=bad)
                eq("refused: " + words, (r.status_code, words in r.json()["detail"]), (400, True))
            url = f"http://127.0.0.1:{server.server_port}/hook"
            r = admin.post(A, json={"webhook": {"enabled": True, "url": url}, "osc": {"enabled": True, "host": "127.0.0.1", "port": udp.getsockname()[1]}})
            eq("saved", (r.status_code, r.json()["webhook"]["enabled"], r.json()["osc"]["port"]), (200, True, udp.getsockname()[1]))
            eq("the viewer port has no routes", viewer.get(A).status_code, 404)
            eq("a member is refused", relay.user("member").get(A).status_code, 403)

        with section("delivery"):
            r = admin.post(A + "/test")
            eq("a test event is sent to both", r.json(), {"ok": True, "detail": "A test event was sent."})
            wait_for(lambda: hooks)
            eq("the webhook got it as JSON from Relay", (hooks[0]["path"], hooks[0]["type"], hooks[0]["agent"], hooks[0]["body"]["event"],
                                                           hooks[0]["body"]["at"].endswith("Z")), ("/hook", "application/json", "Relay", "test", True))
            eq("OSC got /relay/test", udp.recvfrom(2048)[0], osc("/relay/test", "Relay"))

            def pid(n: int) -> str:
                return f"{n:032x}"

            viewer.post("/api/panels/checkin", json={"id": pid(1), "name": "Booth", "version": "0.5.0", "scripts": ["latin"], "feeds": [{"stream": "alert"}]})
            saved = admin.post("/api/admin/alerts", json={"auto_stop_s": 60, "buttons": [{"name": "FOH", "panels": [pid(1)], "screens": ["Booth TV"]}]}).json()
            bid = saved["alerts"]["buttons"][0]["id"]
            hooks.clear()
            viewer.post(f"/api/alerts/{bid}/send", json={"from": "Drums"})
            sent = udp.recvfrom(2048)[0]
            eq("an alert sent goes out", sent, osc("/relay/alert/sent", "FOH", "Drums", "urgent"))
            aid = None
            with relay.client(relay.viewer_url, timeout=5).stream("GET", "/api/alerts/screen", params={"name": "Booth TV"}) as stream:
                for line in stream.iter_lines():
                    if line.startswith("data: "):
                        frame = json.loads(line[len("data: "):])
                        if frame.get("type") == "alert":
                            aid = frame["id"]
                            break
            check("the screen was told the alert", bool(aid), aid)
            viewer.post("/api/alerts/ack", json={"id": aid, "screen": "Booth TV"})
            eq("an acknowledge goes out with where it was seen", udp.recvfrom(2048)[0], osc("/relay/alert/acknowledged", "FOH", "Booth TV", ""))
            wait_for(lambda: len(hooks) >= 2)
            eq("the webhook got both in order", [h["body"]["event"] for h in hooks], ["alert.sent", "alert.acknowledged"])
            eq("and what it says", (hooks[1]["body"]["button"], hooks[1]["body"]["seen_on"], hooks[1]["body"]["from"]), ("FOH", "Booth TV", "Drums"))

        with section("Companion state"):
            st = admin.get(A + "/state").json()
            eq("variables per button, and none on", (st["variables"]["alerts_on"], st["variables"]["foh_state"], st["variables"]["foh_seen_on"],
                                                      st["feedbacks"]["alert_seen"]), ("0", "seen", "Booth TV", [bid]))
            eq("the last event is there for a variable", (st["variables"]["last_event"], st["variables"]["last_from"]), ("alert.acknowledged", "Drums"))
            viewer.post(f"/api/alerts/{bid}/send", json={"from": "Bass"})
            st = admin.get(A + "/state").json()
            eq("a flashing button lights the feedback", (st["variables"]["alerts_on"], st["feedbacks"]["alert_on"]), ("1", [bid]))

        with section("a failure is a fixed sentence"):
            admin.post(A, json={"webhook": {"enabled": True, "url": "http://127.0.0.1:1/"}, "osc": {"enabled": False, "host": "", "port": 8000}})
            r = admin.post(A + "/test")
            eq("the webhook could not be reached", r.json(), {"ok": False, "detail": "The webhook could not be reached."})

        with section("the audit trail"):
            actions = [e["action"] for e in admin.get("/api/admin/audit").json()["entries"]]
            check("changes and tests are recorded", {"alert_events.change", "alert_events.test"} <= set(actions), actions)
finally:
    server.shutdown()
    udp.close()

done()
