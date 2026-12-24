"""The Furman module in the running server (#1142): it opens the serial connection saved on System > Connections and finds
the sequencer on it. The protocol itself is tested in native/modules/furman.

Run: .venv/bin/python tests/test_furman.py
"""
import socketserver
import sys
import threading
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, wait_for  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

REPLIES = {
    "?ROLLCALL": "$ACK 0,CN-1800S,LAST\r\x04",
    "?STATUS 0": "$ACK 0, STATUS\rPROTECT=OK\rALARM=OFF\rBANK1=ON\rBANK2=OFF\rBANK3=OFF\r\x04",
    "?SETTINGS 0": "$ACK 0,SETTINGS\rKEY=REM\r\x04",
    "?VOLTAGE 0": "$ACK 0 VOLTAGE=118.3\r\x04",
    "?CURRENT 0": "$ACK 0, CURRENT=2.4\r\x04",
    "?POWER 0": "$ACK 0, WATTS=283\r\x04",
    "?ID 0": "$ACK 0, ID\rFURMAN\rCN-1800S\r12345678901234\r1.1.1\rFri Mar 16 10:47:00 2012\r\x04",
    "!ALL_OFF 0": "$ACK 0, ALL_OFF\r",
}
heard: list[str] = []


class Furman(socketserver.BaseRequestHandler):
    def handle(self):
        buffer = b""
        while data := self.request.recv(256):
            buffer += data
            while b"\r" in buffer:
                line, buffer = buffer.split(b"\r", 1)
                heard.append(line.decode("ascii"))
                self.request.sendall(REPLIES.get(heard[-1], "$INVALID PARAMETER\r").encode("ascii"))


socketserver.ThreadingTCPServer.daemon_threads = True
fake = socketserver.ThreadingTCPServer(("127.0.0.1", 0), Furman)
threading.Thread(target=fake.serve_forever, daemon=True).start()

with Live(config={"modules": {"furman": {"enabled": True}}}) as relay:
    owner = relay.owner()
    with section("a saved serial connection is what the module opens"):
        made = owner.post("/api/admin/connections", json={"name": "Waveshare", "kind": "serial",
                                                          "link": {"kind": "tcp", "host": "127.0.0.1", "port": fake.server_address[1]}})
        eq("the connection is saved", made.status_code, 200)
        saved = owner.put("/api/admin/furman/settings", json={"connection": made.json()["connection"]["id"],"interval_s": 5})
        eq("and chosen", saved.status_code, 200)
        eq("the page lists it", [c["name"] for c in saved.json()["connections"]], ["Waveshare"])

        def found():
            units = owner.get("/api/admin/furman").json()["units"]
            return units if units and units[0]["serial"] else None

        units = wait_for(found) or []
        eq("the sequencer is read", [(u["model"], u["volts"], u["outlets"]) for u in units], [("CN-1800S", 118.3, [True, False, False])])
        eq("all off is confirmed", owner.post("/api/admin/furman/control", json={"action": "all_off"}).status_code, 200)
        check("and sent by number", "!ALL_OFF 0" in heard, heard)

fake.shutdown()
done()
