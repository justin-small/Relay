"""relay-mock (docs/mock-server.md): a running Relay, set up with what the mock says to enter, talks to every fake in it."""
from __future__ import annotations

import json
import os
import queue
import shutil
import subprocess
import sys
import threading
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import SKIP_MARK, check, done, eq, section, skip, wait_for  # noqa: E402
from _live import NATIVE, Live, free_port, skip_without_server  # noqa: E402

MOCK = NATIVE / "target" / "debug" / "examples" / ("relay-mock.exe" if os.name == "nt" else "relay-mock")

LIGHTKEY = ("lightkey:Main:Walk-in", "lightkey:Main:Worship", "lightkey:Main:Strobe")
VISTA = ("vista:EX.1.0.1.0.0", "vista:EX.1.0.1.0.1", "vista:EX.1.0.1.0.2")
OSC_CUES = LIGHTKEY + VISTA

skip_without_server()
if shutil.which("cargo") is None:
    skip("cargo is not installed")
built = subprocess.run(["cargo", "build", "--locked", "-p", "relay-server", "--example", "relay-mock"], cwd=NATIVE,
                       capture_output=True, text=True, timeout=900)  # allow-timeout: a cold build compiles every dependency
if built.returncode != 0:
    raise RuntimeError("relay-mock does not build:\n" + built.stdout + built.stderr)


def start_mock(osm_port: int) -> tuple[subprocess.Popen, str]:
    proc = subprocess.Popen([str(MOCK), "--base", "0", "--osm", str(osm_port)], stdout=subprocess.PIPE, text=True)
    lines: queue.Queue[str] = queue.Queue()
    threading.Thread(target=lambda: [lines.put(line) for line in proc.stdout], daemon=True).start()
    while True:
        line = lines.get(timeout=5)
        if line.startswith("Control page: "):
            return proc, line.split(": ", 1)[1].strip().rstrip("/")


def switch_findable(d: dict) -> bool:
    """Whether the mock got port 161, the only one discovery asks: macOS and Linux usually refuse it to an ordinary user."""
    return dict(d["snmp_switch"]["setup"])["Range to search"] == "127.0.0.1"


def config_for(d: dict) -> dict:
    """The settings file of a Relay that has typed in everything the mock's page says."""
    def at(device: str, field: str = "Port") -> str:
        return dict(d[device]["setup"])[field]

    def port(device: str) -> int:
        return int(at(device))

    host = "127.0.0.1"
    modules = ["obs", "propresenter", "reaper", "blackmagic", "unifi", "dante", "audio_mixers", "lighting", "wireless_mics",
               "tally_arbiter", "prodmesh_rta", "open_sound_meter", "planning_center", "youtube", "cameras", "alert_events",
               "ups", "network_discovery"]
    config: dict = {"modules": {m: {"enabled": True} for m in modules}}
    config["ups"] = {"units": [{"name": "Rack", "host": host, "port": port("ups")}], "interval_s": 5}
    if switch_findable(d):
        config["network_discovery"] = {"ranges": [host]}
    config["obs"] = {"machines": [{"id": "m1", "name": "OBS", "host": host, "port": port("obs")}],
                     "passwords": json.dumps({"m1": at("obs", "Password")})}
    config["propresenter"] = {"enabled": True, "computers": [{"id": "main", "name": "Pro", "host": host, "port": port("propresenter")}]}
    config["reaper"] = {"machines": [{"id": "r1", "name": "REAPER", "host": host, "port": port("reaper"),
                                      "listen_port": int(at("reaper", "Listen port"))}]}
    config["blackmagic"] = {"devices": [{"id": k, "name": k, "kind": k, "host": host, "port": port(k), "enabled": True}
                                        for k in ("atem", "hyperdeck", "videohub")]}
    config["unifi"] = {"host": host, "port": port("unifi"), "api_key": at("unifi", "API key"),
                       "fingerprint": at("unifi", "Certificate fingerprint")}
    if "allen_heath" in d:
        config["audio_mixers"] = {"desks": [{"id": i, "name": i, "model": m, "host": host, "port": p} for i, m, p in
                                            [("a", "avantis", port("allen_heath")), ("y", "cl5", port("yamaha")),
                                             ("x", "x32", 0), ("w", "wing", 0)]]}
    config["lighting"] = {"programs": [{"id": k, "name": k, "backend": b, "host": host, "port": port(k)} for k, b in
                                       [("tlc", "thelightingcontroller"), ("qlcplus", "qlcplus"), ("lightkey", "lightkey"), ("vista", "vista")]],
                          "passwords": json.dumps({"tlc": at("tlc", "Password")}),
                          # Lightkey and Vista list nothing, so their cues are typed onto a page: only those can be pressed.
                          "pages": [{"id": "osc", "name": "OSC", "cues": [{"id": c, "name": c} for c in OSC_CUES]}]}
    config["wireless_mics"] = {"receivers": [{"id": "a1", "name": "Rack", "host": host, "port": port("shure"), "channels": 2}]}
    config["tally_arbiter"] = {"host": host, "port": port("tally_arbiter")}
    config["prodmesh_rta"] = {"url": at("rta", "Address")}
    config["open_sound_meter"] = {"port": int(at("open_sound_meter"))}
    config["planning_center"] = {"app_id": "mock", "secret": "mock"}
    config["youtube"] = {"client_id": "mock", "client_secret": "mock"}
    video, preset = at("camera_rtsp", "Address"), [{"number": 1, "name": "Wide", "token": "p1"}, {"number": 2, "name": "Tight", "token": "p2"}]
    config["cameras"] = {"cameras": [
        {"id": "c1", "name": "Door", "url": video},
        {"id": "c2", "name": "Balcony", "url": video, "ptz": "onvif", "ptz_address": at("camera_onvif", "ONVIF address"), "presets": preset},
        {"id": "c3", "name": "Stage", "url": video, "ptz": "visca", "ptz_address": at("camera_visca", "PTZ address"), "presets": preset},
    ]}
    return config


with section("relay-mock and Relay together"):
    # The mock takes ports up to 65000, and the system hands out ones above that too.
    mock, url = start_mock(next(p for p in iter(free_port, 0) if p <= 65000))
    try:
        import httpx2 as httpx

        page = httpx.Client(base_url=url, timeout=5)

        def devices() -> dict:
            return {x["id"]: x for x in page.get("/state").json()}

        d = devices()
        env = dict(pair for x in d.values() for pair in x["env"])
        # The webhook hears of an event only when there is one, and Lightkey and Vista only when a cue is pressed.
        quiet = ("webhook", "lightkey", "vista") + (() if switch_findable(d) else ("snmp_switch",))
        talked_to = [k for k, v in d.items() if v["online"] is not None and k not in quiet]
        with Live(config=config_for(d), env=env) as relay:
            owner = relay.owner()
            # These three are asked only when someone looks, so the test looks.
            eq("the lighting page loads", owner.get("/api/admin/lighting").status_code, 200)
            tested = owner.post("/api/admin/planning-center/test", json={}).json()
            eq("Planning Center's connection test reads the mock's service types", [t["name"] for t in tested.get("service_types", [])], ["Sunday Morning"])
            connect = owner.post("/api/admin/youtube/account/connect", json={})
            eq("YouTube's sign-in starts", connect.status_code, 200)
            # A camera is connected to only while it is watched or moved.
            with owner.stream("GET", "/cameras/stream/c1") as picture:
                eq("the fake camera's picture arrives", (picture.status_code, next(picture.iter_bytes())[4:8]), (200, b"ftyp"))
            for camera in ("c2", "c3"):
                moved = owner.post(f"/api/admin/cameras/{camera}/ptz", json={"action": "recall", "preset": 1})
                eq(f"camera {camera} is moved", (moved.status_code, moved.json().get("ok")), (200, True))
            for name in talked_to:
                check(f"Relay talks to the fake {name}", wait_for(lambda: devices()[name]["heard"] > 0, timeout=5),
                      relay.log.read_text(encoding="utf-8", errors="replace")[-2000:])

            # Connecting is not enough: each module has to understand what its fake says.
            def reads(label: str, path: str, found, within: float = 5) -> None:
                last: dict = {}

                def ok() -> bool:
                    last["doc"] = owner.get(f"/api/admin/{path}").json()
                    try:
                        return bool(found(last["doc"]))
                    except (KeyError, IndexError, TypeError):  # not there yet
                        return False

                # allow-timeout: a silent UDP device is only missed after its driver's quiet limit, and a dropped one is retried with a growing wait
                check(label, wait_for(ok, timeout=within), json.dumps(last.get("doc"))[:900])

            reads("OBS is connected", "obs", lambda x: x["machines"][0]["live"]["state"] == "connected")
            reads("REAPER's tracks are read", "reaper", lambda x: x["machines"][0]["state"]["tracks"][0]["name"] == "Pastor")
            reads("the ATEM's inputs are read", "blackmagic", lambda x: x["devices"][0]["inputs"][0]["name"] == "Wide")
            reads("the stage box is found", "dante", lambda x: x["devices"][0]["name"] == "Mock-Stagebox" and x["devices"][0]["reachable"])
            if "allen_heath" in d:
                reads("the desk's channel names are read", "audio_mixers", lambda x: x["desks"][0]["strips"][0]["name"] == "Pastor")
            reads("both lighting programs list their cues", "lighting", lambda x: {c["program"] for c in x["cues"]} == {"tlc", "qlcplus"})
            reads("the wireless channels are read", "wireless-mics", lambda x: x["cards"][0]["name"] == "Pastor")
            reads("the tally is read", "tally-arbiter", lambda x: x["cameras"][0]["program"])
            reads("the analyser is read", "prodmesh-rta", lambda x: x["connected"] and x["signal"] == "ok")
            reads("Open Sound Meter's packets are read", "open-sound-meter", lambda x: x["heard"])
            reads("YouTube's account is connected", "youtube", lambda x: x["account"]["account"] == "Mock Church")
            reads("the UniFi console is read", "unifi", lambda x: x["configured"] and x["api"] == "v2")
            reads("the UPS is read", "ups", lambda x: x["units"][0]["status"] == "mains" and x["units"][0]["charge"] == 100)
            # Each control on the mock's page, read back at the UPS module's next poll.
            for action, value, status in [("source", "battery", "battery"), ("low", "", "low"), ("low", "", "battery"), ("source", "mains", "mains")]:
                eq(f"the fake UPS takes {action}", page.post(f"/act/ups/{action}", json={"value": value}).status_code, 200)
                reads(f"the UPS is shown as {status}", "ups", lambda x, status=status: x["units"][0]["status"] == status, 15)
            if switch_findable(d):
                reads("discovery finds the switch, its addresses and its neighbour", "discovery",
                      lambda x: x["found"][0]["name"] == "mock-switch" and len(x["found"][0]["macs"]) == 2
                      and x["found"][0]["neighbours"] == [{"port": 3, "name": "mock-camera", "their": "eth0"}], 15)
            else:
                print(f"{SKIP_MARK} port 161 is not free to the mock, so discovery was not checked against its switch")

            # And the other way: what Relay is told to do arrives at the fake.
            def does(label: str, path: str, body: dict, arrived, method: str = "POST") -> None:
                r = owner.request(method, f"/api/admin/{path}", json=body)
                check(f"{label}: accepted", r.status_code == 200, f"{r.status_code} {r.text[:300]}")
                check(f"{label}: arrives", wait_for(lambda: arrived(devices()), timeout=5),
                      json.dumps({k: v["state"] for k, v in devices().items() if k in path or k in label.lower()})[:600])

            def said(device: str, key: str, text: str):
                return lambda now: text in json.dumps(now[device]["state"][key])

            reads("ProPresenter's slide is read", "propresenter/live", lambda x: x["title"] == "Great Song" and x["slide_count"] == 3)
            does("ProPresenter stage message", "propresenter/stage", {"text": "Two minutes"}, said("propresenter", "stage message", "Two minutes"))
            does("ATEM program", "blackmagic/program", {"device": "atem", "source": 2}, said("atem", "commands from Relay", "CPgI"))
            does("HyperDeck record", "blackmagic/hyperdeck/record", {"device": "hyperdeck"}, said("hyperdeck", "commands from Relay", "record"))
            # A Videohub route asked of core, as the route editor does it, reaches the router (#836).
            def hub_channel(key: str) -> str:
                chans = owner.get("/api/admin/network/channels").json()["channels"]
                return next((c["ref"] for c in chans if any(e["key"] == key and not e["missing"] for e in c["ends"])), "")

            check("the router's ports are channels", wait_for(lambda: bool(hub_channel("videohub:vout0") and hub_channel("videohub:vin1")), timeout=5))
            does("Videohub route", "routes", {"destination": hub_channel("videohub:vout0"), "source": hub_channel("videohub:vin1")},
                 lambda now: now["videohub"]["state"]["routing (output: input)"]["0"] == 1)
            # And TAKE on the Blackmagic page (#1017).
            does("Videohub TAKE", "blackmagic/videohub/route", {"device": "videohub", "output": 1, "input": 2},
                 lambda now: now["videohub"]["state"]["routing (output: input)"]["1"] == 2)

            # What Relay changes, the fake holds, and Relay reads it back.
            reads("Relay reads the program it set", "blackmagic", lambda x: x["devices"][0]["mix_effects"][0]["program"] == 2)
            eq("and the fake ATEM holds it", devices()["atem"]["state"]["program"], 2)

            webhook = dict(d["webhook"]["setup"])["Address"]
            saved = owner.post("/api/admin/alert-events", json={"webhook": {"enabled": True, "url": webhook}})
            eq("the webhook is typed into Alert events out", saved.status_code, 200)
            does("Alert events out test", "alert-events/test", {}, lambda now: "/relay" in json.dumps(now["webhook"]["state"]))

            if "allen_heath" in d:
                reads("the WING answers", "audio_mixers", lambda x: x["desks"][3]["connected"] and x["desks"][3]["strips"][0]["name"] == "Pastor")
                reads("the WING's meters are read", "audio_mixers", lambda x: x["desks"][3]["strips"][0]["meter"] == -12)
                strips = {x["id"]: x["strips"] for x in owner.get("/api/admin/audio_mixers").json()["desks"]}
                # What each desk holds for a muted channel 1.
                for desk, device, key, muted in [("y", "yamaha", "channel 1 on", "0"), ("x", "x32", "channel 1 on", 0), ("w", "wing", "channel 1 mute", 1)]:
                    check(f"the {device} desk's strips are listed", bool(strips[desk]))
                    does(f"{device} mute", f"audio_mixers/{desk}/control", {"action": "mute", "strip": strips[desk][0]["key"], "value": True},
                         lambda now, device=device, key=key, muted=muted: now[device]["state"][key] == muted)
                does("Allen & Heath mute", "audio_mixers/a/control", {"action": "mute", "strip": strips["a"][0]["key"], "value": True},
                     lambda now: now["allen_heath"]["state"]["channel 1 muted"] is True)
                reads("Relay reads the mutes back", "audio_mixers", lambda x: all(desk["strips"][0]["muted"] for desk in x["desks"]))

            # "Test against my gear" (#936): each step's result, and a trace that names nobody.
            def bench(path: str, **body) -> dict:
                r = owner.post(f"/api/admin/{path}/bench", json={"capture": True, "watch": 0, **body})
                check(f"{path} is tested", r.status_code == 200, f"{r.status_code} {r.text[:300]}")
                report = r.json()
                text = json.dumps(report)
                eq(f"{path}'s report names nobody and no address", [s for s in ("Pastor", "127.0.0.1") if s in text], [])
                check(f"{path}'s trace holds what crossed the connection",
                      {"sent", "heard"} <= {m["dir"] for m in report["trace"]},
                      f"{len(report['trace'])} messages: " + json.dumps(report["trace"][:4] + report["trace"][-4:]))
                eq(f"{path} fails no step", [s for s in report["steps"] if s["result"] == "fail"], [])
                return {s["label"]: s["result"] for s in report["steps"]}

            receiver = bench("wireless-mics/a1")
            eq("the receiver connects and reads its names", (receiver["Connect"], receiver["Channel names"]), ("pass", "pass"))
            if "allen_heath" in d:
                for desk, wrote in [("a", "check"), ("y", "pass"), ("x", "pass"), ("w", "pass")]:
                    steps = bench(f"audio_mixers/{desk}")
                    eq(f"desk {desk} connects, and changes nothing unasked", (steps["Connect"], steps["Mute a test channel"]), ("pass", "skipped"))
                    strip = strips[desk][0]["key"]
                    unconfirmed = owner.post(f"/api/admin/audio_mixers/{desk}/bench", json={"strip": strip})
                    eq(f"desk {desk}: a write check needs confirming", unconfirmed.status_code, 400)
                    eq(f"desk {desk}: the test channel is written", bench(f"audio_mixers/{desk}", strip=strip, confirm=True)["Mute a test channel"], wrote)
                reads("the test channel is left muted, as it was", "audio_mixers", lambda x: all(desk["strips"][0]["muted"] for desk in x["desks"]))

            # Core has recorded each connected desk, so the page can draw its sends (#1048).
            if "allen_heath" in d:
                reads("each desk carries core's gear id", "audio_mixers", lambda x: all(desk["gear_id"] for desk in x["desks"]))

            # The first button of each: QLC+ also lists its grand master and "stop all" after the console's own buttons.
            cues = {c["program"]: c["id"] for c in reversed(owner.get("/api/admin/lighting").json()["cues"]) if c["kind"] == "button"}
            for program in ("tlc", "qlcplus"):
                before = len(devices()[program]["state"]["recent commands"])
                does(f"{program} cue", "lighting/press", {"cue": cues[program]},
                     lambda now, program=program, before=before: len(now[program]["state"]["recent commands"]) > before)

            picked = owner.post("/api/admin/planning-center/service-types", json={"ids": [t["id"] for t in tested["service_types"]]})
            eq("Planning Center's service type is followed", picked.status_code, 200)
            reads("today's plan is read", "planning-center/live", lambda x: x["service_types"][0]["plan"]["title"] == "Mock Sunday" and x["service_types"][0]["items"])

            with section("every device goes away and comes back, with Relay running"):
                def switch(name: str, to: str) -> None:
                    eq(f"the fake {name} goes {to}", page.post(f"/act/{name}/{to}", json={}).status_code, 200)

                was: dict = {}  # each device's status while it was away
                gear: list = []

                def away(name: str, path: str, up, gone, change: tuple[str, str] | None = None, changed=None) -> None:
                    """A device to take offline until `path` says so, change while away, bring back and read again."""
                    gear.append((name, path, up, gone, change, changed))

                away("obs", "obs", lambda x: x["machines"][0]["live"]["state"] == "connected",
                     lambda x: x["machines"][0]["live"]["state"] != "connected",
                     ("cpu", "55"), lambda x: x["machines"][0]["live"]["stats"]["cpu"] == 55)
                away("propresenter", "propresenter/live", lambda x: x["connected"],
                     lambda x: not x["connected"], ("present", "Closing"), lambda x: x["title"] == "Closing")
                away("reaper", "reaper", lambda x: x["machines"][0]["state"]["reached"],
                     lambda x: not x["machines"][0]["state"]["reached"],
                     ("arm", "1"), lambda x: x["machines"][0]["state"]["tracks"][0]["armed"] is False)
                for index, name in enumerate(("atem", "hyperdeck", "videohub")):
                    changes = {
                        "atem": (("program", "3"), lambda x: x["devices"][0]["mix_effects"][0]["program"] == 3),
                        "hyperdeck": (("clip", "Take three.mov"), lambda x: "Take three.mov" in json.dumps(x["devices"][1]["hyperdeck"])),
                        "videohub": (("route", "1"), lambda x: x["devices"][2]["videohub"]["outputs"][2]["input"] == 0),
                    }[name]
                    away(name, "blackmagic", lambda x, i=index: x["devices"][i]["connected"],
                         lambda x, i=index: not x["devices"][i]["connected"], *changes)
                away("unifi", "unifi", lambda x: not x["problem"], lambda x: x["problem"],
                     # The console forgets it at once; Relay keeps it a while, marked missing.
                     ("remove", "Lobby TV"), lambda x: not any(c["name"] == "Lobby TV" and not c["missing"] for c in x["clients"]))
                away("dante", "dante", lambda x: x["devices"][0]["reachable"] is True,
                     lambda x: x["devices"][0]["reachable"] is not True,
                     ("subscribe", "Talk@Mock-Console"), lambda x: "Talk" in json.dumps(x["devices"][0]["subscriptions"]))
                if "allen_heath" in d:
                    for index, name in [(0, "allen_heath"), (1, "yamaha"), (2, "x32"), (3, "wing")]:
                        away(name, "audio_mixers", lambda x, i=index: x["desks"][i]["connected"],
                             lambda x, i=index: not x["desks"][i]["connected"],
                             ("rename" if name in ("allen_heath", "yamaha") else "name", "Guest"),
                             lambda x, i=index: x["desks"][i]["strips"][0]["name"] == "Guest")
                else:
                    print(f"{SKIP_MARK} the sound desk fakes did not start (one of their ports is taken), so no sound desk was checked")
                for program in ("tlc", "qlcplus"):
                    away(program, "lighting", lambda x, p=program: not next(r for r in x["programs"] if r["id"] == p)["error"],
                         lambda x, p=program: next(r for r in x["programs"] if r["id"] == p)["error"],
                         ("add", ""), lambda x, p=program: any(c["program"] == p and c["name"] == "Blackout" for c in x["cues"]))
                away("shure", "wireless-mics", lambda x: x["cards"][0]["online"] is True,
                     lambda x: x["cards"][0]["online"] is not True,
                     ("battery", "33"), lambda x: "33" in json.dumps(x["cards"][0]["battery"]))
                away("tally_arbiter", "tally-arbiter", lambda x: x["connected"], lambda x: not x["connected"],
                     ("program", "d2"), lambda x: x["cameras"][1]["program"])
                away("ups", "ups", lambda x: x["units"][0]["status"] == "mains", lambda x: x["units"][0]["status"] == "lost",
                     ("charge", "55"), lambda x: x["units"][0]["charge"] == 55)
                # The sound levels go to the meters, not into these documents. Relay drops the count and the signal with a
                # connection, so both can only come from the new one.
                away("rta", "prodmesh-rta", lambda x: x["connected"], lambda x: not x["connected"] and x["messages"] == 0,
                     ("silence", ""), lambda x: x["messages"] > 0 and x["signal"] == "silent")
                away("open_sound_meter", "open-sound-meter", lambda x: x["heard"], lambda x: not x["heard"],
                     changed=lambda x: x["packets"] > was["open_sound_meter"]["packets"])

                # All away at once: some are only missed after half a minute, and one after another outlasts run_all's limit.
                for name, path, up, *_ in gear:
                    reads(f"{name}: connected before", path, up, 40)
                for name, *_ in gear:
                    switch(name, "offline")
                for name, path, _, gone, change, _ in gear:
                    reads(f"{name}: Relay says it is gone", path, gone, 70)
                    was[name] = owner.get(f"/api/admin/{path}").json()
                    if change:
                        acted = page.post(f"/act/{name}/{change[0]}", json={"value": change[1]})
                        eq(f"{name}: changed while away", acted.status_code, 200)
                for name, *_ in gear:
                    switch(name, "online")
                for name, path, up, _, _, changed in gear:
                    reads(f"{name}: comes back" + (" with what changed" if changed else ""), path,
                          lambda x, up=up, changed=changed: up(x) and (changed is None or changed(x)), 40)

                # These are only asked when someone does something, so the answer to that is their status.
                def on_request(name: str, ok, change: tuple[str, str] | None = None, changed=None) -> None:
                    check(f"{name}: answers before", wait_for(ok, timeout=40))  # allow-timeout: a failed request backs off
                    switch(name, "offline")
                    check(f"{name}: Relay says it did not answer", wait_for(lambda: not ok(), timeout=40))  # allow-timeout: an open picture ends first
                    if change:
                        eq(f"{name}: changed while away", page.post(f"/act/{name}/{change[0]}", json={"value": change[1]}).status_code, 200)
                    switch(name, "online")
                    check(f"{name}: answers again", wait_for(ok, timeout=40))  # allow-timeout: a failed request backs off
                    if changed:
                        check(f"{name}: with what is new", wait_for(changed, timeout=5), json.dumps(devices()[name]["state"])[:600])

                def answered(path: str, body: dict) -> bool:
                    r = owner.post(path, json=body, timeout=30)
                    return r.status_code == 200 and r.json().get("ok", True) is True

                def heard(name: str, key: str) -> int:
                    return len(devices()[name]["state"][key])

                # A camera takes orders and says nothing of itself, so what is new is an order Relay had not sent before.
                for camera, name in (("c2", "camera_onvif"), ("c3", "camera_visca")):
                    on_request(name, lambda c=camera: answered(f"/api/admin/cameras/{c}/ptz", {"action": "recall", "preset": 1}))
                    before = heard(name, "commands from Relay")
                    check(f"{name}: recalls the other preset", answered(f"/api/admin/cameras/{camera}/ptz", {"action": "recall", "preset": 2}))
                    check(f"{name}: the new order arrives", wait_for(lambda n=name, b=before: heard(n, "commands from Relay") > b, timeout=5))

                def service_types() -> list:
                    r = owner.post("/api/admin/planning-center/test", json={}, timeout=30)
                    return [t["name"] for t in r.json().get("service_types", [])] if r.status_code == 200 else []

                on_request("planning_center", lambda: answered("/api/admin/planning-center/test", {}),
                           ("service_type", "Midweek"), lambda: service_types() == ["Midweek"])

                on_request("webhook", lambda: answered("/api/admin/alert-events/test", {}))
                before = heard("webhook", "received")
                check("webhook: takes another test", answered("/api/admin/alert-events/test", {}))
                check("webhook: and receives it", wait_for(lambda: heard("webhook", "received") > before, timeout=5))

                def youtube_health() -> dict:
                    r = owner.post("/api/admin/youtube/check", json={}, timeout=30)
                    return r.json()["health"] if r.status_code == 200 else {"level": "warn", "detail": r.text}

                on_request("youtube", lambda: youtube_health()["level"] != "warn",
                           ("live", ""), lambda: youtube_health()["detail"] == "Live: Mock service")

                # The fake sends the same pictures for ever, so there is no new value to see: only that they stop and start.
                def picture() -> bool:
                    with owner.stream("GET", "/cameras/stream/c1", timeout=30) as r:
                        return r.status_code == 200 and next(r.iter_bytes(), b"")[4:8] == b"ftyp"

                on_request("camera_rtsp", picture)

                # Lightkey and Vista answer nothing, so Relay cannot know they are away. All that can be shown is that a cue
                # pressed meanwhile is lost and the next one arrives.
                reads("Lightkey and Vista are shown as only sent to", "lighting",
                      lambda x: {p["id"] for p in x["programs"] if not p["answers"]} == {"lightkey", "vista"})
                # What each cue's OSC address holds. A Vista press is two messages, the button down and up.
                for name, cues_of, marks in [("lightkey", LIGHTKEY, ("Walk-in", "Worship", "Strobe")), ("vista", VISTA, ("col/0 ", "col/1 ", "col/2 "))]:
                    def press(cue: str, name: str = name) -> None:
                        eq(f"{name}: {cue} is sent", owner.post("/api/admin/lighting/press", json={"cue": cue}).status_code, 200)

                    def received(name: str = name) -> str:
                        return json.dumps(devices()[name]["state"]["received"])

                    press(cues_of[0])
                    check(f"{name}: the cue arrives", wait_for(lambda: marks[0] in received(), timeout=5), received())
                    switch(name, "offline")
                    press(cues_of[1])
                    switch(name, "online")
                    press(cues_of[2])
                    check(f"{name}: the next cue arrives after it is back", wait_for(lambda: marks[2] in received(), timeout=5), received())
                    check(f"{name}: and the one sent while it was away did not", marks[1] not in received(), received())

        with section("the control page changes a fake"):
            ok = page.post("/act/obs/scene", json={"value": "Worship"})
            eq("an action is accepted", ok.status_code, 200)
            eq("and done", devices()["obs"]["state"]["program"], "Worship")
            eq("a wrong value is refused", page.post("/act/obs/scene", json={"value": "Nowhere"}).status_code, 400)
            eq("a wrong power source is refused", page.post("/act/ups/source", json={"value": "solar"}).status_code, 400)
            for name in ("lightkey", "vista", "open_sound_meter", "reaper", "ups", "snmp_switch"):
                page.post(f"/act/{name}/offline", json={})
                eq(f"{name} can be taken offline", devices()[name]["online"], False)
            page.post("/act/obs/offline", json={})
            eq("a fake can be taken offline", devices()["obs"]["online"], False)
            eq("a form post from another site is refused", page.post("/act/obs/online", data={"value": ""}).status_code, 415)
            eq("another name for this computer is refused", page.get("/state", headers={"Host": "evil.example"}).status_code, 403)
    finally:
        mock.terminate()
        mock.wait(timeout=5)

done()
