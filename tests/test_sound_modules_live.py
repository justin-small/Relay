"""Open Sound Meter and ProdMesh RTA (#149) over HTTP against the running servers (#663, #675, #684): the admin routes and their refusals, a real UDP
packet and a real WebSocket analyser, and the modules switched on and off.

Nothing is
replaced: the packets come from a real UDP socket and the analyser is a real WebSocket server of this test's.

Run: .venv/bin/python tests/test_sound_modules_live.py
"""
from __future__ import annotations

import asyncio
import json
import socket
import sys
import threading
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, wait_for  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

import websockets  # noqa: E402

OSM = "/api/admin/open-sound-meter"
PM = "/api/admin/prodmesh-rta"
BANDS = [60.0 + i for i in range(31)]
connections: list = []


async def handler(ws):
    connections.append(ws)
    # The shape ProdMesh Remote RTA sends.
    await ws.send(json.dumps({"slow_db": 77.0, "fast_db": 77.0, "weighting": "A", "bands_db": BANDS, "signal": {"state": "ok"}}))
    await ws.send("not json")
    try:
        await ws.wait_closed()
    except websockets.ConnectionClosed:
        pass


loop = asyncio.new_event_loop()
ready = threading.Event()
port_box: list[int] = []


def port_free(port: int) -> bool:
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        try:
            probe.bind(("0.0.0.0", port))
        except OSError:
            return False
        return True


def free_udp_port() -> int:
    # Asked of UDP: a port TCP has free can be taken or reserved for UDP, as Windows does with whole ranges.
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def run_server() -> None:
    asyncio.set_event_loop(loop)

    async def main():
        server = await websockets.serve(handler, "127.0.0.1", 0)
        port_box.append(server.sockets[0].getsockname()[1])
        ready.set()
        await asyncio.Future()

    loop.run_until_complete(main())


threading.Thread(target=run_server, daemon=True).start()
ready.wait(5)
ANALYSER = f"ws://127.0.0.1:{port_box[0]}/rta"
UDP_PORT = free_udp_port()

with Live(config={"modules": {"open_sound_meter": {"enabled": True}, "prodmesh_rta": {"enabled": True}}}) as relay:
    admin = relay.owner()
    viewer = relay.viewer()

    with section("Open Sound Meter"):
        r = admin.get(OSM)
        eq("reads", r.status_code, 200)
        eq("the viewer port has no routes", viewer.get(OSM).status_code, 404)
        eq("a member is refused", relay.user("member").put(OSM + "/settings", json={"port": 5000}).status_code, 403)
        eq("a bad group is a 400", admin.put(OSM + "/settings", json={"group": "10.0.0.1"}).status_code, 400)
        eq("a number is not a group", admin.put(OSM + "/settings", json={"group": 5}).json(),
           {"error": "Enter a multicast address such as 239.1.1.1, or leave it empty."})
        r = admin.put(OSM + "/settings", json={"port": UDP_PORT, "weighting": "C", "response": "fast"})
        eq("saved", (r.status_code, r.json()["port"], r.json()["weighting"], r.json()["response"]), (200, UDP_PORT, "C", "fast"))
        check("it listens", wait_for(lambda: admin.get(OSM).json()["listening"]), admin.get(OSM).json())
        tx = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        tx.sendto(b'{"spl": 72.5}', ("127.0.0.1", UDP_PORT))
        tx.sendto(b"what is this", ("127.0.0.1", UDP_PORT))
        tx.close()
        check("both packets are counted", wait_for(lambda: admin.get(OSM).json()["packets"] == 2), admin.get(OSM).json())
        state = admin.get(OSM).json()
        eq("one is not understood and kept", (state["unknown"], state["samples"]), (1, ["what is this"]))
        eq("the test says readings arrive", admin.post("/api/admin/modules/open_sound_meter/test").json(), {"ok": True, "detail": "Readings are arriving."})

    with section("ProdMesh RTA"):
        eq("not set up", admin.get(PM).json()["configured"], False)
        eq("the test says to enter an address", admin.post("/api/admin/modules/prodmesh_rta/test").json(),
           {"ok": False, "detail": "Enter the analyser's address first."})
        eq("a bad address is a 400", admin.put(PM + "/settings", json={"url": "http://x"}).json(),
           {"error": "Enter the analyser's address as ws://host:port/path (or wss://)."})
        eq("a member is refused", relay.user("member").put(PM + "/settings", json={"url": ""}).status_code, 403)
        r = admin.put(PM + "/settings", json={"url": " " + ANALYSER + " "})
        eq("saved, with the address cleaned", (r.status_code, r.json()["url"]), (200, ANALYSER))
        check("it connects and reads", wait_for(lambda: admin.get(PM).json()["connected"] and admin.get(PM).json()["messages"] >= 2), admin.get(PM).json())
        state = admin.get(PM).json()
        eq("the signal, and the message nobody can read", (state["signal"], state["unknown"], state["samples"]), ("ok", 1, ["not json"]))
        eq("the test says readings arrive", admin.post("/api/admin/modules/prodmesh_rta/test").json(), {"ok": True, "detail": "Readings are arriving."})

        async def hang_up():
            for ws in list(connections):
                await ws.close()

        asyncio.run_coroutine_threadsafe(hang_up(), loop).result(5)
        check("a drop is noticed and it reconnects", wait_for(lambda: len(connections) >= 2 and admin.get(PM).json()["connected"], timeout=8.0))  # allow-timeout: the client backs off a second before it reconnects
        admin.put(PM + "/settings", json={"url": ""})
        eq("an empty address switches it off", (admin.get(PM).json()["configured"], admin.get(PM).json()["connected"]), (False, False))

    with section("the audit trail"):
        actions = [e["action"] for e in admin.get("/api/admin/audit").json()["entries"]]
        check("each change is recorded", "open_sound_meter.settings" in actions and actions.count("prodmesh_rta.settings") >= 2, actions)

    with section("switched off"):
        eq("the Owner switches both off", [admin.post(f"/api/admin/modules/{m}", json={"enabled": False}).status_code for m in ("open_sound_meter", "prodmesh_rta")], [200, 200])
        eq("they answer 404 at once", (admin.get(OSM).status_code, admin.get(PM).status_code), (404, 404))

    with section("the switch starts and stops the modules"):
        eq("both on again", [admin.post(f"/api/admin/modules/{m}", json={"enabled": True}).status_code for m in ("open_sound_meter", "prodmesh_rta")], [200, 200])
        check("the meter listens again on its saved port", wait_for(lambda: admin.get(OSM).json()["listening"]), admin.get(OSM).json())
        before = len(connections)
        admin.put(PM + "/settings", json={"url": ANALYSER})
        check("the analyser is connected", wait_for(lambda: len(connections) > before and admin.get(PM).json()["connected"]))
        eq("both off", [admin.post(f"/api/admin/modules/{m}", json={"enabled": False}).status_code for m in ("open_sound_meter", "prodmesh_rta")], [200, 200])
        check("the analyser's connection is closed", wait_for(lambda: all(ws.close_code is not None for ws in connections)))
        check("and the meter's port is free", wait_for(lambda: port_free(UDP_PORT)))

done()
