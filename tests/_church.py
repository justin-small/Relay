"""Grace Hill Church: a made-up church on a real Relay, for looking at every page as an operator would see it on a Sunday.

`Church` starts relay-mock with a whole service in it, a `relay-server` that is set up against every fake (the settings
tests/test_mock_devices_live.py proves), and then fills in the rest through the operator's own API: people, screens, boards,
signage, crew, racks. A request that is refused stops it, so what the pages show is known to be a setup Relay accepts.

The ports are fixed, because pages print them: only one runs at a time on a computer. Every name, address and word is
invented. Nothing here reads or writes the user's own Relay, and no provider is billed (RELAY_DEMO plays canned captions).
"""
from __future__ import annotations

import io
import os
import struct
import threading
import time
import zlib
from pathlib import Path

from _harness import wait_for
from _live import PASSWORD, Live
from _mock import Mock

BASE = 46100                    # relay-mock takes BASE to BASE + 99
VIEWER, ADMIN, JOIN, SIGNAGE, SHARE, OSM = 46200, 46201, 46202, 46203, 46204, 46205
NAME = "Grace Hill Church"
OWNER = "owner"
PANELS = {"Stage left": "a" * 32, "Lobby door": "b" * 32, "Nursery": "c" * 32}

# Modules the mock has no fake for, but whose pages have something to show without gear.
ALSO = ["crew", "signage", "signage_web", "parent_paging", "stage_timer", "talkback", "intercom", "button_surface"]
# Left off, because their pages would show the computer they run on or the network it is on: NDI and Furman search the
# network, Ableton and the RF monitor look for programs and USB devices, Remote access asks Cloudflare.

# The church is where it is between two and three in the afternoon now, whenever the tests run (relay-mock's church.rs says the same
# to Planning Center): no schedule below is running then, and today's service is never cut in two by midnight.
ZONE = f"Etc/GMT{time.gmtime().tm_hour - 14:+d}"

SCHEDULES = [{"id": i, "name": name, "kind": "weekly", "days": [day], "start": start, "end": end, "timezone": ZONE, "enabled": True}
             for i, name, day, start, end in (("sun930", "Sunday 9:30", 0, "09:15", "10:45"), ("sun1115", "Sunday 11:15", 0, "11:00", "12:30"),
                                              ("wedyouth", "Wednesday Youth", 3, "18:45", "20:15"))]


def settings(mock: Mock) -> dict:
    """The mock's known-good settings, with a church's names and the parts of Relay that need no gear."""
    c = mock.config()
    c["modules"].update({m: {"enabled": True} for m in ALSO})
    c.update({
        "source_language": "ENGLISH", "timezone": ZONE,
        "targets": {"SPANISH": {"enabled": True}, "KOREAN": {"enabled": True}, "PORTUGUESE": {"enabled": True}, "FRENCH": {"enabled": False}},
        "schedules": SCHEDULES,
        "recording": {"enabled": True, "dir": "recordings", "keep_runs": 20},
        "crew": {"name": "Grace Hill crew", "show_plan": True, "join_port": JOIN},
        "signage": {"port": SIGNAGE},
        "signage_web": {"links": [{"id": "wx", "name": "Weather radar", "kind": "web", "url": "https://weather.invalid/radar"}]},
        "parent_paging": {"mode": "queue", "message": "Parent Page", "token": "code", "timeout_min": 10},
        "automation": {"rules": [{"id": "r1", "name": "Record when the service starts", "enabled": True, "cooldown_s": 60, "when": {},
                                  "trigger": {"kind": "captions.started", "value": ""},
                                  "actions": [{"action": "alerts.send", "value": "Speed up"}]}]},
    })
    c["cameras"]["share_port"] = SHARE
    c["planning_center"].update({"service_types": ["7", "8"], "show_notes": True, "rundown": {"screen": True}})
    c["obs"]["machines"][0]["name"] = "Stream PC"
    c["propresenter"]["computers"][0]["name"] = "FOH ProPresenter"
    c["reaper"]["machines"][0]["name"] = "Multitrack Mac"
    c["wireless_mics"]["receivers"][0]["name"] = "Stage rack"
    c["ups"]["units"][0]["name"] = "Booth rack"
    names = {"atem": "ATEM 1 M/E", "hyperdeck": "HyperDeck Studio", "videohub": "Smart Videohub",
             "a": "Front of house", "y": "Monitors", "x": "Youth room", "w": "Broadcast",
             "tlc": "House lights", "qlcplus": "Stage wash", "lightkey": "Lobby lights", "vista": "Youth lights"}
    for row in c["blackmagic"]["devices"] + c.get("audio_mixers", {}).get("desks", []) + c["lighting"]["programs"]:
        row["name"] = names[row["id"]]
    c["lighting"]["pages"][0]["name"] = "Lobby and youth"
    for cue in c["lighting"]["pages"][0]["cues"]:
        cue["name"] = cue["name"].split(":")[-1].replace("EX.1.0.1.0.", "Youth ")
    # The driver loads a page far faster than a person: tests/e2e/support/live.ts says why the limits are roomy.
    c["security"] = {"rate": {"default": [60000, 60], "operator": [24000, 60], "static": [60000, 60], "login": [1000, 60]}}
    return c


def picture(red: int, green: int, blue: int) -> bytes:
    """A 640 by 360 PNG, shaded from one colour to a darker one, standing in for a church's own slide."""
    rows = b"".join(b"\0" + bytes((red * (720 - y) // 720, green * (720 - y) // 720, blue * (720 - y) // 720)) * 640 for y in range(360))
    out = io.BytesIO(b"")
    out.write(b"\x89PNG\r\n\x1a\n")
    for kind, data in ((b"IHDR", struct.pack(">IIBBBBB", 640, 360, 8, 2, 0, 0, 0)), (b"IDAT", zlib.compress(rows)), (b"IEND", b"")):
        out.write(struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data)))
    return out.getvalue()


class Church:
    """The mock and a seeded Relay, running; `with` stops both."""

    def __init__(self) -> None:
        self.closing = threading.Event()
        self.mock = Mock(base=BASE, osm=OSM, church=True)
        try:
            env = {**self.mock.env, "RELAY_DEMO": "1", "RELAY_INSTALL_NAME": NAME,
                   # Intercom without its media server: a developer's own LiveKit is not started, and none is downloaded.
                   "RELAY_LIVEKIT": os.devnull, "RELAY_LIVEKIT_NO_DOWNLOAD": "1"}
            self.relay = Live(config=settings(self.mock), env=env)
            self.relay.viewer_port, self.relay.admin_port = VIEWER, ADMIN
            self.relay.config.update(port=VIEWER, admin_port=ADMIN)
            self.relay.start()
            self.owner = self.relay.owner()
            self._seed()
            self.logs = self._logs()
            self.settle()
            self.own = self._own()
        except BaseException:
            self.stop()
            raise

    def __enter__(self) -> "Church":
        return self

    def __exit__(self, *exc) -> None:
        self.stop()

    def stop(self) -> None:
        self.closing.set()
        if getattr(self, "relay", None) is not None:
            self.relay.stop()
        self.mock.stop()

    def ask(self, method: str, path: str, body: object = None, who=None, **kwargs) -> dict:
        said = (who or self.owner).request(method, path, **({"json": body} if body is not None else {}), **kwargs)
        if said.status_code != 200:
            raise RuntimeError(f"the church could not be set up: {method} {path} {body}: {said.status_code} {said.text[:500]}")
        return said.json()

    def _seed(self) -> None:
        if not wait_for(lambda: self.owner.get("/api/admin/signage").status_code == 200, timeout=30):  # allow-timeout: a busy computer opens its store late
            raise RuntimeError("signage never opened")
        self._people()
        self._alerts()
        self._screens()
        self._crew()
        self._racks()
        self.ask("POST", "/api/admin/parent-paging/rooms", {"location_id": "301", "name": "Nursery (0 to 2)"})
        self.ask("POST", "/api/admin/parent-paging/rooms", {"location_id": "302", "name": "Toddlers"})
        for name in ("Production", "Band", "Hospitality"):
            self.ask("POST", "/api/admin/intercom/channels", {"name": name})
        self.ask("POST", "/api/admin/youtube/account/connect", {})

    def _people(self) -> None:
        for username, name, role in (("ben", "Ben Walkowski", "admin"), ("sarah", "Sarah Lindqvist", "operator"),
                                     ("usher", "Usher station", "viewer"), ("marcus", "Marcus Adeyemi", "member")):
            self.relay.user(role, username)
            row = next(u for u in self.ask("GET", "/api/admin/users")["users"] if u["username"] == username)
            self.ask("PUT", f"/api/admin/users/{row['id']}", {"name": name})

    def _alerts(self) -> None:
        screen = self.relay.viewer()
        self._panels(screen)
        threading.Thread(target=self._keep_panels, daemon=True).start()
        everywhere = {"panels": list(PANELS.values()), "screens": ["Stage display"]}
        saved = self.ask("POST", "/api/admin/alerts", {"auto_stop_s": 120, "buttons": [
            {"name": "Nursery parent needed", "icon": "bell", **everywhere}, {"name": "Medical", "icon": "people", **everywhere},
            {"name": "Speed up", "icon": "headphones", **everywhere}]})
        for button in saved["alerts"]["buttons"][:2]:
            self.ask("POST", f"/api/alerts/{button['id']}/send", {"from": "Booth"}, who=screen)
            self.ask("POST", f"/api/alerts/{button['id']}/cancel", {}, who=screen)
            sent = int(time.time())     # the history lists alerts of one second in any order
            if not wait_for(lambda sent=sent: int(time.time()) > sent):
                raise RuntimeError("this computer's clock stands still")

    def _panels(self, screen) -> None:
        for name, pid in PANELS.items():
            self.ask("POST", "/api/panels/checkin", {"id": pid, "name": name, "version": "0.5.0", "scripts": ["latin"],
                                                     "feeds": [{"stream": "alert"}]}, who=screen)

    def _keep_panels(self) -> None:
        """A panel that has not checked in for a minute is shown as gone."""
        screen = self.relay.viewer()
        while not self.closing.wait(10):
            try:
                self._panels(screen)
            except Exception:
                if not self.closing.is_set():       # Relay was stopped in the middle of a check-in
                    raise

    def _screens(self) -> None:
        self.ask("POST", "/api/admin/overlays", {"name": "Livestream lower third", "settings": {"lang": "spanish"}})
        made = self.ask("POST", "/api/admin/boards", {"name": "Stage left monitor"})
        items, x, y = [], 0, 0
        for kind in made["catalogue"]:
            if kind["w"] > 12 or kind.get("fields") or len(items) == 6:
                continue
            if x + kind["w"] > 12:
                x, y = 0, y + 3
            if y + kind["h"] > 8:
                continue
            items.append({"id": f"i{len(items)}", "type": kind["type"], "x": x, "y": y, "w": kind["w"], "h": kind["h"], "style": kind["style"]})
            x += kind["w"]
        self.ask("PUT", f"/api/admin/boards/{made['saved']}", {"name": "Stage left monitor", "public": True,
                                                              "pages": [{"id": "p1", "name": "Service", "items": items}]})

        loop = self.ask("POST", "/api/admin/signage/playlists", {"name": "Sunday lobby loop"})
        media = []
        for name, colour in (("Welcome", (52, 98, 168)), ("Fall retreat", (176, 92, 44)), ("Coffee bar", (58, 122, 84))):
            sent = self.ask("POST", f"/api/admin/signage/media?name={name.replace(' ', '%20')}.png&width=640&height=360",
                            content=picture(*colour), headers={"content-type": "application/octet-stream"})
            media.append(sent["id"])
        self.ask("PUT", f"/api/admin/signage/playlists/{loop['id']}/items", {"items": [{"source": "media", "ref": m, "duration_s": 3600} for m in media]})
        group = self.ask("POST", "/api/admin/signage/groups", {"name": "Lobby"})
        for name, slug in (("Lobby TV 1", "lobby-1"), ("Cafe menu board", "cafe")):
            self.ask("POST", "/api/admin/signage/screens", {"name": name, "slug": slug, "playlist_id": loop["id"], "group_id": group["id"]})
        self.ask("POST", "/api/admin/signage/slots", {"target": "all", "playlist_id": loop["id"], "schedule_ref": "schedule:relay:sun930"})

    def _crew(self) -> None:
        for title, position, items in (("Camera setup", "Camera 1", ["Power on", "White balance", "Check tally"]),
                                       ("Front of house", "Front of House", ["Line check", "Batteries in", "Recording armed"]),
                                       ("Everyone", "", ["Phone silent", "Sign in with the producer"])):
            self.ask("POST", "/crew/api/checklists/templates", {"title": title, "position": position, "items": items})
        self.ask("POST", "/api/admin/crew/calltimes", {"kind": "fixed", "weekday": 0, "clock": "07:30", "team": "Band", "message": "Band call: stage, line check"})
        for words in ("Doors open in ten minutes.", "Copy, stage is ready."):
            self.ask("POST", "/crew/api/chat/send", {"channel": "team", "body": words})

    def _racks(self) -> None:
        made = self.ask("POST", "/api/admin/network/racks", {"name": "Booth rack", "place": "Booth", "height": 12})
        rack, library = made["racks"][0]["id"], [g["kind"] for g in made["library"]]
        for place, kind in enumerate(library[:3]):
            self.ask("POST", f"/api/admin/network/racks/{rack}/gear", {"kind": kind, "unit": 1 + 3 * place})

    def _logs(self) -> dict[str, dict]:
        """The audit log and the timeline with only what was just set up: every page that is opened later adds to the real ones."""
        out = {}
        for path in ("/api/admin/audit", "/api/admin/timeline"):
            body = self.ask("GET", path)
            entries = [e for e in body["entries"] if e.get("actor_name") or e.get("actor")]
            out[path] = {**body, "entries": entries, "more": False}
        return out

    def _own(self) -> list[str]:
        """The names and addresses of the computer this runs on, as Relay found them."""
        hosts = self.ask("GET", "/api/admin/security")["hosts"]
        here = [d for d in self.ask("GET", "/api/admin/network/map")["devices"] if d["kind"] == "relay"]
        return [h for h in hosts if not h.startswith("relay-")] + [x for d in here for x in (d.get("host"), *d["ips"]) if x]

    def settle(self) -> None:
        """Wait until Relay has heard from every fake, so that a page opened now is full. On a busy computer one can drop out and
        come back while the pages are looked at."""
        def heard(path: str, found) -> None:
            last: dict = {}

            def ok() -> bool:
                last["doc"] = self.owner.get(f"/api/admin/{path}").json()
                try:
                    return bool(found(last["doc"]))
                except (KeyError, IndexError, TypeError):
                    return False
            if not wait_for(ok, timeout=30):  # allow-timeout: a first UDP connection can be missed and is retried with a growing wait
                raise RuntimeError(f"{path} never read its fake: {str(last.get('doc'))[:800]}")

        heard("obs", lambda x: x["machines"][0]["live"]["state"] == "connected")
        heard("propresenter/live", lambda x: x["connected"])
        heard("reaper", lambda x: x["machines"][0]["state"]["tracks"][0]["name"])
        heard("blackmagic", lambda x: x["connected"] == 3)
        heard("dante", lambda x: x["devices"][0]["reachable"])
        heard("wireless-mics", lambda x: x["cards"][0]["online"])
        heard("tally-arbiter", lambda x: x["connected"])
        heard("prodmesh-rta", lambda x: x["connected"])
        heard("open-sound-meter", lambda x: x["heard"])
        heard("ups", lambda x: x["units"][0]["status"] == "mains")
        heard("unifi", lambda x: not x["problem"])
        heard("planning-center/live", lambda x: x["service_types"][0]["items"])
        heard("youtube", lambda x: x["account"]["account"])
        if "audio_mixers" in self.relay.config:
            heard("audio_mixers", lambda x: all(d["connected"] for d in x["desks"]))
        heard("network/map", lambda x: not any(d.get("offline") for d in x["devices"]))

    def cookies(self, url: str, client=None) -> list[dict]:
        """The sign-in of `client` (the Owner's by default), for a browser context."""
        return [{"name": c.name, "value": c.value, "url": url} for c in (client or self.owner).cookies.jar]


def serve() -> None:
    """Run the church until Ctrl+C, to look round it by hand."""
    with Church() as church:
        print(f"""
{NAME} is open.
  Operator panel   {church.relay.admin_url}/admin   (its certificate is its own: accept it)
  Sign in as       {OWNER}, or ben (admin), sarah (operator), usher (viewer), marcus (member)
  Password         {PASSWORD}
  Viewer pages     {church.relay.viewer_url}/
  Signage          {church.relay.module_url('signage')}/signage/lobby-1
  The fake gear    {church.mock.url}/
  Its files        {Path(church.relay.home)} (deleted when you stop)
Ctrl+C stops it.""", flush=True)
        try:
            church.relay.server.wait()
        except KeyboardInterrupt:
            print("\nClosing.")
