"""An install upgraded from a Python release keeps its Blackmagic setup (#665).

Python moved a device's name, model, drawing, place and order into core gear, its connector notes into ports, cables
into core cables and Videohub presets into core salvos, and left only the connection in config.json. The rows below are
written as Python left them, into the database a started server made, and the server is started again on them.
"""
from __future__ import annotations

import json
import sqlite3
import sys
from contextlib import closing
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

NOW = "2026-06-01T10:00:00+00:00"
# What Python's `settings_for_file` kept: how to reach each device, and nothing else. Switched off so nothing connects.
DEVICES = [
    {"id": "aaaa1111", "kind": "atem", "host": "127.0.0.1", "port": 9, "enabled": False, "tally": False, "tally_offset": 0},
    {"id": "bbbb2222", "kind": "videohub", "host": "127.0.0.2", "port": 9, "enabled": False},
    {"id": "cccc3333", "kind": "hyperdeck", "host": "127.0.0.3", "port": 9, "enabled": False},
]
PAGE = "/api/admin/blackmagic"


def database(relay: Live) -> Path:
    found = sorted(Path(relay.home).rglob("relay.db"))
    if len(found) != 1:
        raise RuntimeError(f"expected one relay.db, found {found}")
    return found[0]


def as_python_left_it(db: sqlite3.Connection) -> None:
    def add(table: str, **row) -> int:
        marks = ", ".join("?" * len(row))
        return db.execute(f"insert into {table} ({', '.join(row)}) values ({marks})", list(row.values())).lastrowid

    room = add("places", name="Equipment room", created_at=NOW)
    rack = add("racks", place_id=room, name="Rack 1", created_at=NOW)

    def gear(device: str, name: str, position: int, **row) -> int:
        gid = add("gear", name=name, named=1, position=position, created_at=NOW, **row)
        add("gear_keys", key=f"blackmagic:{device}", gear_id=gid)
        return gid

    # The router is above the switcher in the rack, unlike the order in config.json.
    atem = gear("aaaa1111", "Main switcher", 1, kind="atem", model="ATEM 2 M/E", drawing="atem4me", rack_id=rack)
    hub = gear("bbbb2222", "Booth router", 0, kind="videohub", model="Videohub 40x40", rack_id=rack)
    gear("cccc3333", "Sermon recorder", 2, kind="hyperdeck", model="HyperDeck Studio", place_id=room)

    def port(gid: int, key: str, note: str = "") -> int:
        return add("ports", gear_id=gid, key=key, note=note, created_at=NOW)

    sdi_out = port(atem, "out1", "To the projector")
    sdi_in = port(hub, "in1")
    add("cables", port_a=sdi_out, port_b=sdi_in, by="operator", created_at=NOW)

    def end(key: str, direction: str, label: str) -> int:
        channel = add("channels", kind="video", created_at=NOW)
        add("channel_ends", channel_id=channel, provider="blackmagic", key=key, direction=direction, gear_name=label,
            created_at=NOW)
        return channel

    screen, camera = end("bbbb2222:vout0", "destination", "Output 1"), end("bbbb2222:vin2", "source", "Input 3")
    salvo = add("salvos", name="Sunday", scope="blackmagic:bbbb2222", created_at=NOW)
    add("salvo_routes", salvo_id=salvo, destination=screen, source=camera)


def by_id(state: dict) -> dict:
    return {d["id"]: d for d in state["devices"]}


def rows(relay: Live, sql: str, *args) -> list:
    with closing(sqlite3.connect(database(relay))) as db:
        return db.execute(sql, args).fetchall()


config = {"modules": {"blackmagic": {"enabled": True}}, "blackmagic": {"devices": DEVICES}}
with Live(config=config) as relay:
    owner = relay.owner()
    with section("seed what Python left"):
        relay._end(relay.server)
        with closing(sqlite3.connect(database(relay))) as db, db:
            # The first start already listed the devices from config.json; Python's database had only its own rows.
            for table in ("salvo_routes", "salvos", "channel_ends", "channels", "cables", "ports", "gear_keys", "gear",
                          "racks", "places"):
                db.execute(f"delete from {table}")
            as_python_left_it(db)
        relay.restart_server()
        owner = relay.owner()

    with section("the page shows it again"):
        state = owner.get(PAGE).json()
        eq("in rack order", [d["name"] for d in state["devices"]], ["Booth router", "Main switcher", "Sermon recorder"])
        got = by_id(state)
        atem, hub, deck = got["aaaa1111"], got["bbbb2222"], got["cccc3333"]
        eq("model", atem["model"], "ATEM 2 M/E")
        eq("drawing", atem["drawing"], "atem4me")
        eq("in the rack", (atem["place"], hub["place"], deck["place"]), ("rack", "rack", "shelf"))
        eq("connector note", atem["notes"], {"out1": "To the projector"})
        eq("cable", [(c["a"], c["b"], c["by"]) for c in state["cables"]],
           [(["aaaa1111", "out1"], ["bbbb2222", "in1"], "operator")])
        eq("preset", [p["name"] for p in hub["presets"]], ["Sunday"])
        eq("nothing was copied", rows(relay, "select count(*) from gear where kind in ('atem','videohub','hyperdeck')"),
           [(3,)])

    with section("changes go to the same rows"):
        eq("rename", owner.put(f"{PAGE}/devices/aaaa1111", json={"name": "Sanctuary switcher"}).status_code, 200)
        eq("the gear", rows(relay, "select g.name from gear g join gear_keys k on k.gear_id = g.id where k.key = ?",
                            "blackmagic:aaaa1111"), [("Sanctuary switcher",)])
        eq("note", owner.post(f"{PAGE}/notes", json={"device": "aaaa1111", "port": "out1", "text": "To TD"}).status_code,
           200)
        eq("the port", rows(relay, "select note from ports where key = 'out1'"), [("To TD",)])
        cable = owner.get(PAGE).json()["cables"][0]["id"]
        eq("remove the cable", owner.delete(f"{PAGE}/cables/{cable}").status_code, 200)
        eq("no cable row", rows(relay, "select count(*) from cables"), [(0,)])
        preset = by_id(owner.get(PAGE).json())["bbbb2222"]["presets"][0]["id"]
        eq("remove the preset", owner.delete(f"{PAGE}/videohub/presets/bbbb2222/{preset}").status_code, 200)
        eq("no salvo row", rows(relay, "select count(*) from salvos"), [(0,)])
        relay.restart_server()
        owner = relay.owner()
        eq("kept over a restart", by_id(owner.get(PAGE).json())["aaaa1111"]["name"], "Sanctuary switcher")
        check("config.json holds no names", "switcher" not in relay.config_path.read_text(encoding="utf-8").lower())

    with section("what the Rust releases wrote to config.json since the upgrade"):
        relay._end(relay.server)
        stored = json.loads(relay.config_path.read_text(encoding="utf-8"))
        devices = {d["id"]: d for d in stored["blackmagic"]["devices"]}
        devices["aaaa1111"].update(name="Switcher", notes={"out1": "Older note", "in2": "Lectern camera"})
        devices["bbbb2222"].update(name="Renamed since", presets=[{"id": "p1", "name": "Rehearsal", "routes": {"0": 3}}])
        relay.config_path.write_text(json.dumps(stored), encoding="utf-8")
        relay.restart_server()
        owner = relay.owner()
        got = by_id(owner.get(PAGE).json())
        eq("a default name replaces nothing", got["aaaa1111"]["name"], "Sanctuary switcher")
        eq("a typed name is kept", got["bbbb2222"]["name"], "Renamed since")
        eq("notes only where a connector had none", got["aaaa1111"]["notes"], {"out1": "To TD", "in2": "Lectern camera"})
        eq("preset moved", [p["name"] for p in got["bbbb2222"]["presets"]], ["Rehearsal"])
        left = json.loads(relay.config_path.read_text(encoding="utf-8"))["blackmagic"]["devices"]
        eq("moved once", [k for d in left for k in ("name", "model", "notes", "presets") if d.get(k)], [])

done()
