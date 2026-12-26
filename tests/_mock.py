"""relay-mock (docs/mock-server.md) for a test: build it, start it, and the settings of a Relay that is set up against it.

    from _mock import Mock

    with Mock() as mock:
        with Live(config=mock.config(), env=mock.env) as relay:
            mock.act("obs", "scene", "Worship")
            mock.devices()["obs"]["state"]["program"]

The settings are the ones tests/test_mock_devices_live.py checks: each module is known to talk to its fake with them.
"""
from __future__ import annotations

import json
import os
import queue
import subprocess
import threading

from _live import NATIVE, free_port

BINARY = NATIVE / "target" / "debug" / "examples" / ("relay-mock.exe" if os.name == "nt" else "relay-mock")
HOST = "127.0.0.1"
MODULES = ["obs", "propresenter", "reaper", "blackmagic", "unifi", "dante", "audio_mixers", "lighting", "wireless_mics",
           "tally_arbiter", "prodmesh_rta", "open_sound_meter", "planning_center", "youtube", "cameras", "alert_events",
           "ups", "network_discovery"]

LIGHTKEY = ("lightkey:Main:Walk-in", "lightkey:Main:Worship", "lightkey:Main:Strobe")
VISTA = ("vista:EX.1.0.1.0.0", "vista:EX.1.0.1.0.1", "vista:EX.1.0.1.0.2")


def build_mock() -> None:
    built = subprocess.run(["cargo", "build", "--locked", "-p", "relay-server", "--example", "relay-mock"], cwd=NATIVE,
                           capture_output=True, text=True, timeout=900)  # allow-timeout: a cold build compiles every dependency
    if built.returncode != 0:
        raise RuntimeError("relay-mock does not build:\n" + built.stdout + built.stderr)


def switch_findable(d: dict) -> bool:
    """Whether the mock got port 161, the only one discovery asks: macOS and Linux usually refuse it to an ordinary user."""
    return dict(d["snmp_switch"]["setup"])["Range to search"] == HOST


def config_for(d: dict) -> dict:
    """The settings file of a Relay that has typed in everything the mock's page says."""
    def at(device: str, field: str = "Port") -> str:
        return dict(d[device]["setup"])[field]

    def port(device: str) -> int:
        return int(at(device))

    config: dict = {"modules": {m: {"enabled": True} for m in MODULES}}
    config["ups"] = {"units": [{"name": "Rack", "host": HOST, "port": port("ups")}], "interval_s": 5}
    if switch_findable(d):
        config["network_discovery"] = {"ranges": [HOST]}
    config["obs"] = {"machines": [{"id": "m1", "name": "OBS", "host": HOST, "port": port("obs")}],
                     "passwords": json.dumps({"m1": at("obs", "Password")})}
    config["propresenter"] = {"enabled": True, "computers": [{"id": "main", "name": "Pro", "host": HOST, "port": port("propresenter")}]}
    config["reaper"] = {"machines": [{"id": "r1", "name": "REAPER", "host": HOST, "port": port("reaper"),
                                      "listen_port": int(at("reaper", "Listen port"))}]}
    config["blackmagic"] = {"devices": [{"id": k, "name": k, "kind": k, "host": HOST, "port": port(k), "enabled": True}
                                        for k in ("atem", "hyperdeck", "videohub")]}
    config["unifi"] = {"host": HOST, "port": port("unifi"), "api_key": at("unifi", "API key"),
                       "fingerprint": at("unifi", "Certificate fingerprint")}
    if "allen_heath" in d:
        config["audio_mixers"] = {"desks": [{"id": i, "name": i, "model": m, "host": HOST, "port": p} for i, m, p in
                                            [("a", "avantis", port("allen_heath")), ("y", "cl5", port("yamaha")),
                                             ("x", "x32", 0), ("w", "wing", 0)]]}
    config["lighting"] = {"programs": [{"id": k, "name": k, "backend": b, "host": HOST, "port": port(k)} for k, b in
                                       [("tlc", "thelightingcontroller"), ("qlcplus", "qlcplus"), ("lightkey", "lightkey"), ("vista", "vista")]],
                          "passwords": json.dumps({"tlc": at("tlc", "Password")}),
                          # Lightkey and Vista list nothing, so their cues are typed onto a page: only those can be pressed.
                          "pages": [{"id": "osc", "name": "OSC", "cues": [{"id": c, "name": c} for c in LIGHTKEY + VISTA]}]}
    config["wireless_mics"] = {"receivers": [{"id": "a1", "name": "Rack", "host": HOST, "port": port("shure"), "channels": 2}]}
    config["tally_arbiter"] = {"host": HOST, "port": port("tally_arbiter")}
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


class Mock:
    """The mock server, running; `with` stops it. `base` 0 takes any free ports, `church` holds a whole made-up service."""

    def __init__(self, base: int = 0, osm: int = 0, church: bool = False):
        build_mock()
        # The mock takes ports up to 65000, and the system hands out ones above that too.
        osm = osm or next(p for p in iter(free_port, 0) if p <= 65000)
        command = [str(BINARY), "--base", str(base), "--osm", str(osm)] + (["--church"] if church else [])
        self.process = subprocess.Popen(command, stdout=subprocess.PIPE, text=True)
        self._client = None
        try:
            self.url = self._address()
        except BaseException:
            self.stop()
            raise

    def _address(self) -> str:
        lines: queue.Queue[str | None] = queue.Queue()

        def read() -> None:
            for line in self.process.stdout:
                lines.put(line)
            lines.put(None)

        threading.Thread(target=read, daemon=True).start()
        while (line := lines.get(timeout=5)) is not None:
            if line.startswith("Control page: "):
                return line.split(": ", 1)[1].strip().rstrip("/")
        raise RuntimeError("relay-mock stopped before it was ready (its reason is above)")

    def __enter__(self) -> "Mock":
        return self

    def __exit__(self, *exc) -> None:
        self.stop()

    def stop(self) -> None:
        if self._client is not None:
            self._client.close()
        self.process.terminate()
        self.process.wait(timeout=5)

    @property
    def page(self):
        """The control page, as an httpx client."""
        if self._client is None:
            import httpx2 as httpx
            self._client = httpx.Client(base_url=self.url, timeout=5)
        return self._client

    def devices(self) -> dict:
        return {x["id"]: x for x in self.page.get("/state").json()}

    @property
    def env(self) -> dict:
        """What a debug build of Relay needs to find the fakes no setting can point it at."""
        return dict(pair for x in self.devices().values() for pair in x["env"])

    def config(self) -> dict:
        return config_for(self.devices())

    def act(self, device: str, action: str, value: str = "") -> None:
        """Press one of the control page's buttons ("offline" and "online" are on every device)."""
        said = self.page.post(f"/act/{device}/{action}", json={"value": value})
        if said.status_code != 200:
            raise RuntimeError(f"the fake {device} refused {action} {value!r}: {said.status_code} {said.text}")
