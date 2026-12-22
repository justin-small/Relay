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
from _harness import check, done, eq, section, skip, wait_for  # noqa: E402
from _live import NATIVE, Live, free_port, skip_without_server  # noqa: E402

MOCK = NATIVE / "target" / "debug" / "examples" / ("relay-mock.exe" if os.name == "nt" else "relay-mock")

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


def config_for(d: dict) -> dict:
    """The settings file of a Relay that has typed in everything the mock's page says."""
    def at(device: str, field: str = "Port") -> str:
        return dict(d[device]["setup"])[field]

    def port(device: str) -> int:
        return int(at(device))

    host = "127.0.0.1"
    modules = ["obs", "propresenter", "reaper", "blackmagic", "unifi", "dante", "audio_mixers", "lighting", "wireless_mics",
               "tally_arbiter", "prodmesh_rta", "open_sound_meter", "planning_center", "youtube", "cameras", "alert_events"]
    config: dict = {"modules": {m: {"enabled": True} for m in modules}}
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
        config["audio_mixers"] = {"desks": [{"id": i, "name": i, "model": m, "host": host} for i, m in
                                            [("a", "avantis"), ("y", "cl5"), ("x", "x32"), ("w", "wing")]]}
    config["lighting"] = {"programs": [{"id": k, "name": k, "backend": b, "host": host, "port": port(k)} for k, b in
                                       [("tlc", "thelightingcontroller"), ("qlcplus", "qlcplus")]],
                          "passwords": json.dumps({"tlc": at("tlc", "Password")})}
    config["wireless_mics"] = {"receivers": [{"id": "a1", "name": "Rack", "host": host, "port": port("shure"), "channels": 2}]}
    config["tally_arbiter"] = {"host": host, "port": port("tally_arbiter")}
    config["prodmesh_rta"] = {"url": at("rta", "Address")}
    config["open_sound_meter"] = {"port": int(at("open_sound_meter"))}
    config["planning_center"] = {"app_id": "mock", "secret": "mock"}
    config["youtube"] = {"client_id": "mock", "client_secret": "mock"}
    video, preset = at("camera_rtsp", "Address"), [{"number": 1, "name": "Wide", "token": "p1"}]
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
        talked_to = [k for k, v in d.items() if v["online"] is not None and k not in ("webhook", "lightkey", "vista")]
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
            def reads(label: str, path: str, found) -> None:
                last: dict = {}

                def ok() -> bool:
                    last["doc"] = owner.get(f"/api/admin/{path}").json()
                    try:
                        return bool(found(last["doc"]))
                    except (KeyError, IndexError, TypeError):  # not there yet
                        return False

                check(label, wait_for(ok, timeout=5), json.dumps(last.get("doc"))[:600])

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

        with section("the control page changes a fake"):
            ok = page.post("/act/obs/scene", json={"value": "Worship"})
            eq("an action is accepted", ok.status_code, 200)
            eq("and done", devices()["obs"]["state"]["program"], "Worship")
            eq("a wrong value is refused", page.post("/act/obs/scene", json={"value": "Nowhere"}).status_code, 400)
            for name in ("lightkey", "vista", "open_sound_meter", "reaper"):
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
