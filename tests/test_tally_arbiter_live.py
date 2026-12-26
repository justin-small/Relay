"""Tally Arbiter (#244) over HTTP against the running servers (#663, #672): the address and its refusals, a real Socket.IO conversation with a fake Tally
Arbiter, the cameras it serves, and the module switched on and off.

Nothing is replaced: the Tally Arbiter is a real WebSocket server of this test's.

Run: .venv/bin/python tests/test_tally_arbiter_live.py
"""
from __future__ import annotations

import asyncio
import json
import sys
import threading
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, wait_for  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

import websockets  # noqa: E402

A = "/api/admin/tally-arbiter"
BUSES = [{"id": "pv", "type": "preview"}, {"id": "pg", "type": "program"}]
joined: list[str] = []
sockets: list = []
on_program = {"d1"}
WIDE, PASTOR = {"id": "d1", "name": "Wide"}, {"id": "d2", "name": "Pastor"}
listed = [WIDE, PASTOR]


def event(name: str, *args) -> str:
    return "42" + json.dumps([name, *args], separators=(",", ":"))


def states(device: str) -> list[dict]:
    return [{"busId": b, "deviceId": device, "sources": ["s"] if (b == "pg" and device in on_program) else []} for b in ("pv", "pg")]


async def handler(ws):
    sockets.append(ws)
    await ws.send('0{"sid":"abc","pingInterval":25000,"pingTimeout":20000}')
    try:
        await serve_frames(ws)
    except websockets.ConnectionClosed:
        pass


async def serve_frames(ws):
    async for frame in ws:
        if frame == "40":
            await ws.send('40{"sid":"xyz"}')
        elif frame.startswith("42"):
            name, *args = json.loads(frame[2:])
            if name == "devices":
                await ws.send(event("devices", listed))
            elif name == "bus_options":
                await ws.send(event("bus_options", BUSES))
            elif name == "listenerclient_connect":
                joined.append(args[0]["deviceId"])
                await ws.send(event("device_states", states(args[0]["deviceId"])))


loop = asyncio.new_event_loop()
ready = threading.Event()
port_box: list[int] = []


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
PORT = port_box[0]

def tally_now(relay) -> dict:
    """The first message on the viewer port's tally feed: what a camera screen is told."""
    with relay.client(relay.viewer_url, timeout=5).stream("GET", "/stream", params={"stream": "tally"}) as stream:
        for line in stream.iter_lines():
            if line.startswith("data: "):
                return json.loads(line[len("data: "):])
    return {}


with Live(config={"modules": {"tally_arbiter": {"enabled": True}}}) as relay:
    admin = relay.owner()
    viewer = relay.viewer()

    with section("not set up"):
        r = admin.get(A)
        eq("nothing yet", (r.status_code, r.json()), (200, {"host": "", "port": 4455, "configured": False, "connected": False, "error": "", "cameras": [],
                                                                "pins": [], "devices": []}))
        eq("the viewer port has no routes", viewer.get(A).status_code, 404)
        eq("a member is refused", relay.user("member").get(A).status_code, 403)
        eq("a member cannot change it", relay.user("member").put(A + "/settings", json={"host": "10.0.0.5"}).status_code, 403)
        eq("the test says to enter an address", admin.post("/api/admin/modules/tally_arbiter/test").json(),
           {"ok": False, "detail": "Enter Tally Arbiter's address first."})
        eq("a member cannot run the test", relay.user("member").post("/api/admin/modules/tally_arbiter/test").status_code, 403)
        eq("nobody is on air", (tally_now(relay)["cameras"], tally_now(relay)["active"]), ([], False))
        eq("a bad address is a 400", admin.put(A + "/settings", json={"host": "a b/c"}).json(),
           {"error": "That is not an address: use the computer's IP address or name."})
        eq("a number is not an address", admin.put(A + "/settings", json={"host": 5}).json(), {"error": "Enter Tally Arbiter's address."})

    with section("following a server"):
        r = admin.put(A + "/settings", json={"host": " 127.0.0.1 ", "port": PORT})
        eq("saved, with the address cleaned", (r.status_code, r.json()["host"], r.json()["port"], r.json()["configured"]), (200, "127.0.0.1", PORT, True))
        check("it connects", wait_for(lambda: admin.get(A).json()["connected"]))
        check("it learns the cameras", wait_for(lambda: len(admin.get(A).json()["cameras"]) == 2))
        eq("their names and tally", [(c["n"], c["name"], c["program"], c["preview"]) for c in admin.get(A).json()["cameras"]],
           [(1, "Wide", True, False), (2, "Pastor", False, False)])
        eq("it joined each device as a listener", sorted(joined), ["d1", "d2"])
        eq("the test says connected", admin.post("/api/admin/modules/tally_arbiter/test").json(), {"ok": True, "detail": "Connected."})
        shown = tally_now(relay)
        eq("the camera screens are told", (shown["live"], shown["next"], shown["active"], [c["name"] for c in shown["cameras"]]),
           ([1], [], True, ["Wide", "Pastor"]))
        on_program.clear()
        on_program.add("d2")
        for d in ("d1", "d2"):
            asyncio.run_coroutine_threadsafe(sockets[-1].send(event("device_states", states(d))), loop).result(5)
        check("a change arrives", wait_for(lambda: [c["program"] for c in admin.get(A).json()["cameras"]] == [False, True]))
        eq("and so do the screens", tally_now(relay)["live"], [2])

    with section("a pinned number"):
        def screens() -> list[tuple]:
            return [(c["n"], c["name"], c["program"]) for c in tally_now(relay)["cameras"]]

        eq("a member cannot pin", relay.user("member").put(A + "/pins", json={"n": 2, "device": "d2"}).status_code, 403)
        eq("an unknown device is refused", admin.put(A + "/pins", json={"n": 2, "device": "nobody"}).json(),
           {"error": "Tally Arbiter does not list that device now."})
        eq("pinned", admin.put(A + "/pins", json={"n": 2, "device": "d2"}).json()["pins"],
           [{"n": 2, "device": "d2", "name": "Pastor", "available": True}])
        def list_now(*devices: dict) -> None:
            listed[:] = devices
            asyncio.run_coroutine_threadsafe(sockets[-1].send(event("devices", listed)), loop).result(5)

        list_now(PASTOR, WIDE)
        check("it stays on its device when the order changes",
              wait_for(lambda: screens() == [(1, "Pastor", True), (2, "Pastor", True)]), screens())
        list_now(WIDE, {"id": "d3", "name": "Pastor"})
        check("gone, with a namesake in its place, it shows no camera", wait_for(lambda: screens() == [(1, "Wide", False)]), screens())
        eq("and the page says it is unavailable", admin.get(A).json()["pins"][0]["available"], False)
        list_now(WIDE, PASTOR)
        check("back again", wait_for(lambda: screens() == [(1, "Wide", False), (2, "Pastor", True)]), screens())
        eq("unpinned", admin.put(A + "/pins", json={"n": 2, "device": ""}).json()["pins"], [])

    with section("a failure is a sentence"):
        r = admin.put(A + "/settings", json={"host": "127.0.0.1", "port": 1})
        check("a server that is not there", wait_for(lambda: admin.get(A).json()["error"] == "Could not reach Tally Arbiter"), admin.get(A).json())
        eq("and no cameras", admin.get(A).json()["cameras"], [])
        eq("the test says why", admin.post("/api/admin/modules/tally_arbiter/test").json(), {"ok": False, "detail": "Could not reach Tally Arbiter"})
        eq("the screens are cleared", tally_now(relay)["active"], False)
        admin.put(A + "/settings", json={"host": "", "port": 4455})
        eq("an empty address is not set up", admin.get(A).json()["configured"], False)

    with section("the audit trail"):
        entries = [e for e in admin.get("/api/admin/audit").json()["entries"] if e["action"] == "tally_arbiter.settings"]
        check("each change is recorded", len(entries) >= 3, entries)

done()
