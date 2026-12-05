"""Intercom remote (#277): who may connect from outside, the remote socket, the bridge's state machine and the
fixed list of routes the tunnel carries.

Offline: a throwaway database, the app's own lifespan, a fake Cloudflare (relay-cloud) and a fake audio side. The
audio bridge's helpers (the mixer engine in mixbus.py, down-mixing, the fallback when the libraries are missing) are checked here;
its livekit and aiortc calls need real sessions and are not. Run: python tests/test_intercom_remote.py
"""
import asyncio
import json
import os
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
TMP = tempfile.mkdtemp()
os.environ["RELAY_CONFIG"] = os.path.join(TMP, "config.json")
os.environ["RELAY_ANNOUNCE"] = "0"
os.environ["RELAY_LIVEKIT_NO_DOWNLOAD"] = "1"
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _db  # noqa: E402

_db.start()
_db.reset()

from fastapi.testclient import TestClient  # noqa: E402
from starlette.websockets import WebSocketDisconnect  # noqa: E402

from app import config, db, users  # noqa: E402
from app.main import app  # noqa: E402
from app.modules.intercom import store as istore  # noqa: E402
from app.modules.intercom.presence import presence  # noqa: E402
from app.modules.intercom_remote import bridge as bridge_mod, cloud, remote, routes, store  # noqa: E402
from app.modules.intercom_remote.bridge import Bridge, backoff, bridge, mic_name, track_name  # noqa: E402

from _harness import capture_log, check, eq, section, wait_for  # noqa: E402


class FakeMedia:
    def __init__(self):
        self.calls = []
        self.up = True
        self.missing = ""

    def unavailable(self):
        return self.missing

    async def open(self):
        self.calls.append(("open",))

    async def close(self):
        self.calls.append(("close",))

    def alive(self):
        return self.up

    async def listen(self, channel_id, cf, name):
        self.calls.append(("listen", channel_id, cf, name))

    async def unlisten(self, channel_id):
        self.calls.append(("unlisten", channel_id))

    async def talk(self, channel_id, user_id, device_id, cf, name):
        self.calls.append(("talk", channel_id, user_id, device_id, cf, name))

    async def untalk(self, channel_id, device_id):
        self.calls.append(("untalk", channel_id, device_id))

    def feed(self, channel_id, source, lane, gain_db=0.0):
        self.calls.append(("feed", channel_id, lane, gain_db))
        return True

    def unfeed(self, channel_id, lane):
        self.calls.append(("unfeed", channel_id, lane))


CLOUD: list[tuple] = []
OPENED = iter(f"sess{n:08d}" for n in range(1, 1000))
cloud.open_session = lambda: (CLOUD.append(("open",)), next(OPENED))[1]
cloud.tracks_new = lambda sid, body: (CLOUD.append(("tracks_new", sid, body)),
                                      {"sessionDescription": {"type": "answer", "sdp": "v=0"}})[1]
cloud.renegotiate = lambda sid, body: (CLOUD.append(("renegotiate", sid, body)), {})[1]
cloud.close_session = lambda sid: CLOUD.append(("close", sid))
cloud.reachable = lambda: True
TURN = {"iceServers": [{"urls": ["stun:stun.cloudflare.com:3478"]},
                       {"urls": ["turns:turn.cloudflare.com:443?transport=tcp"], "username": "u", "credential": "c"}]}
TURN_CALLS: list[str] = []


def _fake_call(method, path, body=None):
    TURN_CALLS.append(path)
    if isinstance(TURN, Exception):
        raise TURN
    return TURN


cloud._call = _fake_call

users.SCRYPT_N = 2 ** 10
istore.forget()
store.forget()
config.save({"admin_token": "t0ken", "port": 8000, "admin_port": 8001, "modules": {
    "intercom": {"enabled": True}, "remote_access": {"enabled": True}, "intercom_remote": {"enabled": True}}})
istore.ready()
store.ready()
alice = users.create("alice", "Alice", "member", "correct horse", temporary=False)
bob = users.create("bob", "Bob", "member", "correct horse", temporary=False)
owner = users.create("owner", "Owner", "owner", "correct horse", temporary=False)
general = istore.create_channel("General")
stage = istore.create_channel("Stage")
istore.set_member(general["id"], alice.id, priority=2)
istore.set_member(stage["id"], alice.id)
istore.set_member(general["id"], bob.id)
for ch in (general, stage):
    db.execute("insert into intercom_user_choices (user_id, channel_id, talk_selected, listen_selected, volume)"
               " values (?, ?, 1, 1, 100)", (alice.id, ch["id"]))


def run(coro):
    return asyncio.run(coro)


# ------------------------------------------------------------------ the bridge's state machine
with section("TURN for phones on networks that block direct UDP"):
    eq("Relay's cloud is asked for TURN credentials", (cloud.ice_servers(), TURN_CALLS), (TURN["iceServers"], ["/v1/realtime/turn"]))
    cloud.ice_servers()
    eq("they are reused by the install's phones, not fetched for each", len(TURN_CALLS), 1)
    cloud._turn["until"] = 0
    TURN = cloud.CloudError("rate_limited", 429)
    eq("without them a phone still gets Cloudflare's STUN", cloud.ice_servers(), cloud.STUN_ONLY)
    cloud.ice_servers()
    eq("and a failure is not retried for every phone", len(TURN_CALLS), 2)
    TURN = {"iceServers": [{"urls": ["stun:stun.cloudflare.com:3478"]},
                           {"urls": ["turns:turn.cloudflare.com:443?transport=tcp"], "username": "u", "credential": "c"}]}
    cloud._turn["until"] = 0
    check("once the cloud answers again, TURN is back", len(cloud.ice_servers()) == 2)

with section("backoff"):
    eq("1, 2, 4, 8, 16, 30, then every 30 s", [backoff(n) for n in range(9)], [1, 2, 4, 8, 16, 30, 30, 30, 30])
    eq("a channel's track name", track_name(7), "ch7")
    eq("a phone's microphone track name", mic_name(12), "mic12")

with section("the bridge connects, notices the link go and comes back"):
    b = Bridge()
    media = FakeMedia()
    sleeps, states, lost = [], [], []
    failures = [cloud.CloudError("network"), cloud.CloudError("network")]
    real_open = cloud.open_session

    def flaky():
        if failures:
            raise failures.pop(0)
        return real_open()

    cloud.open_session = flaky
    health = iter([False, False])
    cloud.reachable = lambda: next(health, False)

    async def fake_sleep(s):
        sleeps.append(s)
        if len(sleeps) >= 6:
            raise asyncio.CancelledError

    async def on_lost():
        lost.append(b.state)

    async def go():
        b.sleep, b.on_lost, b.on_state = fake_sleep, on_lost, states.append
        b.begin(media)
        try:
            await b._task
        except asyncio.CancelledError:
            pass

    run(go())
    eq("waits 1 s then 2 s after two failures, then watches every 10 s", sleeps[:4], [1, 2, 10, 10])
    eq("after the link is lost it starts again from 1 s", sleeps[4], 1)
    check("it went connecting, reconnecting, connected, reconnecting",
          states[:4] == ["connecting", "reconnecting", "connecting", "reconnecting"] and "connected" in states, states)
    eq("remote phones are dropped once, when the link is lost", lost, ["reconnecting"])
    check("one session was made per connect", ("open",) in media.calls)
    cloud.open_session = real_open
    cloud.reachable = lambda: True

with section("a bridge without its audio libraries says so and never connects"):
    b2 = Bridge()
    m2 = FakeMedia()
    m2.missing = "The audio bridge is not installed in this version of Relay."

    async def go2():
        b2.begin(m2)

    run(go2())
    eq("state", (b2.state, b2.detail), ("missing", m2.missing))

# ------------------------------------------------------------------ who may connect remotely
with section("remote allowed users"):
    check("nobody is allowed until an admin says so", not store.allowed(alice.id))
    try:
        store.sign_in("alice", "correct horse")
        check("a user not marked remote allowed is refused", False)
    except Exception as e:  # noqa: BLE001
        check("a user not marked remote allowed is refused", getattr(e, "status", 0) == 403, repr(e))
    try:
        store.sign_in("alice", "wrong")
        check("a wrong password is refused with the same answer", False)
    except Exception as e:  # noqa: BLE001
        same = getattr(e, "message", "")
        check("a wrong password is refused with the same answer", getattr(e, "status", 0) == 403, repr(e))
    store.set_allowed(alice.id, True, owner.id)
    check("an admin marks alice", store.allowed(alice.id))
    cred, row, user = store.sign_in("alice", "correct horse", name="Alice remote")
    check("she gets her own credential", isinstance(cred, str) and len(cred) > 20 and row["name"] == "Alice remote")
    check("which is a remote one", store.is_remote_device(row["id"]))
    local_cred, local_dev = __import__("app.modules.intercom.devices", fromlist=["x"]).create(alice.id)
    check("a local phone's credential is not a remote one", not store.is_remote_device(local_dev["id"]))
    people = {p["id"]: p for p in store.people()}
    eq("the list shows who is allowed and their remote phones", (bool(people[alice.id]["allowed"]),
       people[alice.id]["phones"], bool(people[bob.id]["allowed"])), (True, 1, False))
    kinds = {e["kind"] for e in istore.events(200)}
    check("it is all in the connection log", {"remote_allowed", "remote_signed_in"} <= kinds, kinds)

# ------------------------------------------------------------------ the routes the tunnel carries
with section("the exposed routes are a fixed list"):
    mine = {(m, r.path) for r in routes.router.routes for m in (getattr(r, "methods", None) or {"WEBSOCKET"})
            if not r.path.startswith("/api/admin/")}
    mine = {("WEBSOCKET" if m == "GET" and r.path.endswith("/ws") else m, p) for (m, p) in mine
            for r in [next(x for x in routes.router.routes if x.path == p)]}
    eq("exactly the sign-in and the socket", sorted(mine), sorted(routes.REMOTE_ROUTES))
    check("every one is under the module's prefix", all(p.startswith("/intercom/remote/") for _m, p in routes.REMOTE_ROUTES))

with section("main-bus feeds saved for a channel (#616)"):
    from app.modules.intercom_remote import feeds, IntercomRemote

    eq("a bad list is made safe: duplicates, out-of-range lanes and junk are dropped, gain is limited",
       feeds.clean_list([{"channel": 1, "lane": 2, "gain_db": -3}, {"channel": 1, "lane": 2}, {"channel": 1, "lane": 33},
                         {"channel": 0, "lane": 1}, "x", {"channel": "a", "lane": 1},
                         {"channel": 2, "lane": 1, "gain_db": 99}]),
       [{"channel": 1, "lane": 2, "gain_db": -3.0}, {"channel": 2, "lane": 1, "gain_db": 12.0}])
    eq("the module's settings keep only the list", IntercomRemote().clean({"feeds": [{"channel": 1, "lane": 1}], "x": 1}),
       {"feeds": [{"channel": 1, "lane": 1, "gain_db": 0.0}]})
    eq("nothing saved is an empty list", IntercomRemote().clean(None), {"feeds": []})

    fm2 = FakeMedia()
    first = [{"channel": 1, "lane": 3, "gain_db": -6.0}, {"channel": 2, "lane": 4, "gain_db": 0.0}]
    feeds.save(first)
    eq("it is saved in the module's settings", feeds.saved(), first)
    feeds.apply_channel(fm2, 1)
    eq("a channel's mix starting brings in that channel's feeds only", fm2.calls, [("feed", 1, 3, -6.0)])
    fm2.calls.clear()
    second = [{"channel": 1, "lane": 3, "gain_db": -9.0}, {"channel": 1, "lane": 5, "gain_db": 0.0}]
    feeds.save(second)
    feeds.change(fm2, {1: 1}, first, second)
    eq("a change drops what was removed and updates the rest, only on channels being heard",
       sorted(fm2.calls), [("feed", 1, 3, -9.0), ("feed", 1, 5, 0.0), ("unfeed", 2, 4)])
    eq("a feed whose channel nobody listens to is waiting",
       [f["state"] for f in feeds.status(fm2, {})["feeds"]], ["waiting", "waiting"])

    class Mix:
        def status(self):
            return {"lanes": [{"patched": True}, {"patched": False}, {"patched": True}],
                    "outputs": [{"id": "ch1", "underruns": 2, "resyncs": 1, "queued_ms": 61.04}]}

        def feed_status(self, channel_id, lane):
            return {"carried": 480, "refused": 0, "dropped": 3} if lane == 3 else None

    fm2.mix = Mix()
    st = feeds.status(fm2, {1: 1})
    eq("the mixer's lanes and glitches are reported",
       st["mixer"], {"lanes_total": 32, "lanes_used": 2,
                     "outputs": [{"channel": 1, "underruns": 2, "resyncs": 1, "queued_ms": 61.0}]})
    eq("a carried feed shows its counters", st["feeds"][0],
       {"channel": 1, "lane": 3, "gain_db": -9.0, "state": "carried", "carried": 480, "refused": 0, "dropped": 3})
    eq("a feed the mixer has no lane for is refused", st["feeds"][1]["state"], "refused")

    heard = []
    b3 = Bridge()
    b3.media, b3.state, b3.session_id = fm2, "connected", "s"
    b3.on_listen = lambda m, c: heard.append(c)
    run(b3.pull_tracks([1, 2]))
    run(b3.pull_tracks([1]))
    eq("the bridge says when a channel's mix starts, once", heard, [1, 2])
    feeds.save([])

# ------------------------------------------------------------------ the remote socket
viewer = "http://relay.local:8000"


def hello(ws, credential):
    ws.send_text(json.dumps({"type": "hello", "credential": credential}))


def get(ws):
    return json.loads(ws.receive_text())


from app.modules.intercom_remote import media as _media  # noqa: E402

# With livekit and aiortc installed the real audio side would start and run its own connect loop; the test stands in
# for it, so the lifespan gets one that is never available.
_media.load = lambda: _media.NoMedia("test")

with TestClient(app, base_url=viewer) as client:
    # The app's own lifespan started the module with no audio side; stand in a working one.
    fm = FakeMedia()
    bridge.media = fm
    bridge.session_id = "bridge001"
    bridge._set("connected", "Connected to Cloudflare")

    with section("the remote phone page may use the microphone, and only it"):
        r = client.get("/intercom/remote/")
        eq("the page is served", r.status_code, 200)
        check("its Permissions-Policy allows the microphone for itself",
              "microphone=(self)" in r.headers.get("permissions-policy", ""), r.headers.get("permissions-policy"))
        check("its script does not get it", "microphone=()" in client.get(
            "/intercom/remote/phone.js").headers.get("permissions-policy", ""))

    with section("signing in over the remote address"):
        r = client.post("/intercom/remote/api/sign-in", json={"username": "alice", "password": "correct horse"})
        eq("an allowed user signs in", r.status_code, 200)
        body = r.json()
        cred = body["credential"]
        eq("…and is told where the socket is", body["socket"], "/intercom/remote/ws")
        r = client.post("/intercom/remote/api/sign-in", json={"username": "bob", "password": "correct horse"})
        eq("someone not marked remote allowed is refused", r.status_code, 403)
        r = client.post("/intercom/remote/api/sign-in", json={"username": "alice", "password": "nope"})
        eq("a wrong password is refused the same way", r.status_code, 403)
        routes._tries.clear(), routes._logged.clear()
        eq("thirty tries per address in ten minutes (#278), room for a whole team on one network",
           (routes.SIGN_INS_PER_WINDOW, routes.SIGN_IN_WINDOW_S), (30, 600.0))
        for _ in range(routes.SIGN_INS_PER_WINDOW):
            client.post("/intercom/remote/api/sign-in", json={"username": "x", "password": "y"})
        with capture_log("relay.intercom_remote") as logged:
            codes = [client.post("/intercom/remote/api/sign-in",
                                 json={"username": "alice", "password": "correct horse"}).status_code for _ in range(3)]
        eq("too many tries from one address are refused, the right password too", codes, [429] * 3)
        eq("the refusal is logged once per window, not per try", len(logged), 1)
        routes._tries.clear(), routes._logged.clear()

    with section("a local credential is refused on the remote socket"):
        with client.websocket_connect("/intercom/remote/ws") as ws:
            hello(ws, local_cred)
            try:
                ws.receive_text()
                check("refused", False)
            except WebSocketDisconnect as e:
                eq("refused", e.code, 4401)

    with section("a remote phone connects and listens and talks through Cloudflare"):
        CLOUD.clear()
        with client.websocket_connect("/intercom/remote/ws") as ws:
            hello(ws, cred)
            w = get(ws)
            eq("welcome, with the user's channels", (w["type"], sorted(c["id"] for c in w["channels"])),
               ("welcome", sorted([general["id"], stage["id"]])))
            check("it is registered like any phone", presence.online(w["device"]["id"]))
            ws.send_text(json.dumps({"type": "token", "channel": general["id"]}))
            check("a LiveKit token is refused remotely", get(ws)["type"] == "error")
            ws.send_text(json.dumps({"type": "cf.pull"}))
            check("pulling before a session is refused", get(ws)["type"] == "error")
            ws.send_text(json.dumps({"type": "cf.open"}))
            s = get(ws)
            eq("a Cloudflare session of its own", s["type"], "cf.session")
            check("with TURN servers to connect through", any(
                u.startswith("turns:") for x in s.get("iceServers", []) for u in x["urls"]), s.get("iceServers"))
            ws.send_text(json.dumps({"type": "cf.pull", "tracks": [{"trackName": "someone-elses"}]}))
            p = get(ws)
            eq("Relay picks what it pulls", p["type"], "cf.pulled")
            pulled = [c for c in CLOUD if c[0] == "tracks_new"][-1]
            names = sorted(t["trackName"] for t in pulled[2]["tracks"])
            eq("only its listening channels' mixes, from the bridge's session",
               (names, {t["sessionId"] for t in pulled[2]["tracks"]}),
               (sorted([track_name(general["id"]), track_name(stage["id"])]), {"bridge001"}))
            check("the mixes were started on the audio side",
                  {c[1] for c in fm.calls if c[0] == "listen"} == {general["id"], stage["id"]})
            ws.send_text(json.dumps({"type": "cf.push", "sessionDescription": {"type": "offer", "sdp": "v=0"}, "mid": "0"}))
            eq("pushing the microphone is answered", get(ws)["type"], "cf.pushed")
            pushed = [c for c in CLOUD if c[0] == "tracks_new"][-1]
            eq("under a name Relay chose", pushed[2]["tracks"][0]["trackName"], mic_name(w["device"]["id"]))
            check("nothing is pulled before the phone says its connection is up", not [c for c in fm.calls if c[0] == "talk"])
            n = len(CLOUD)
            ws.send_text(json.dumps({"type": "cf.pull"}))
            check("pulling the mixes before its connection is up is refused at once, without asking Cloudflare",
                  get(ws)["type"] == "error" and len(CLOUD) == n)
            ws.send_text(json.dumps({"type": "cf.connected"}))
            eq("its connection being up is acknowledged", get(ws)["type"], "cf.ack")
            check("and handed to the audio side, soon after, for each channel it may talk on",
                  wait_for(lambda: {c[1] for c in fm.calls if c[0] == "talk"} == {general["id"], stage["id"]}, 8.0))
            ws.send_text(json.dumps({"type": "cf.push", "sessionDescription": {"type": "offer", "sdp": ""}, "mid": "0"}))
            eq("a bad offer is refused", get(ws)["type"], "error")
            ws.send_text(json.dumps({"type": "cf.renegotiate", "sessionDescription": {"type": "answer", "sdp": "v=0"}}))
            eq("an answer is passed on", get(ws)["type"], "cf.renegotiated")
            big = "v=0\r\n" + "a=candidate:1 1 udp 1 203.0.113.1 3478 typ relay raddr 0.0.0.0 rport 0\r\n" * 90
            check("an answer with many TURN candidates is over the intercom's usual 4 KB", len(big) > 4096)
            ws.send_text(json.dumps({"type": "cf.renegotiate", "sessionDescription": {"type": "answer", "sdp": big}}))
            eq("…and still passed on for a remote phone", get(ws)["type"], "cf.renegotiated")
            ws.send_text(json.dumps({"type": "cf.diag", "ice": "checking", "local": ["host udp v6"] * 50, "pairs": "x" * 999}))
            eq("why audio did not connect is logged and acknowledged", get(ws)["type"], "cf.ack")
            ws.send_text(json.dumps({"type": "talk.request", "channels": [general["id"]]}))
            msgs = [get(ws) for _ in range(2)]
            check("talking goes through the same arbiter as a local phone",
                  any(m.get("type", "").startswith("talk") for m in msgs), msgs)
            dev_id = w["device"]["id"]
        wait = __import__("_harness").wait_for
        check("closing the socket frees its Cloudflare session and mixes",
              wait(lambda: any(c == ("close", s["sessionId"]) for c in CLOUD)) and
              wait(lambda: {c[1] for c in fm.calls if c[0] == "unlisten"} == {general["id"], stage["id"]}))
        check("the session is on record", wait(lambda: any(
            x["user_id"] == alice.id and x["ended_at"] for x in store.sessions())))

    with section("the internet goes: remote phones are told and cut, local ones stay"):
        local_cred2, _d = __import__("app.modules.intercom.devices", fromlist=["x"]).create(bob.id)
        with client.websocket_connect("/intercom/remote/ws") as rws, client.websocket_connect("/intercom/ws") as lws:
            hello(rws, cred)
            get(rws)
            hello(lws, local_cred2)
            eq("the local phone is on", get(lws)["type"], "welcome")
            client.portal.call(remote.crew.drop_all, "link_lost")
            m = get(rws)
            eq("the remote phone is told", (m["type"], m["state"]), ("link", "lost"))
            try:
                rws.receive_text()
                check("and disconnected", False)
            except WebSocketDisconnect as e:
                eq("and disconnected", e.code, remote.CODE_LINK_LOST)
            lws.send_text(json.dumps({"type": "ping"}))
            eq("the local phone carries on", get(lws)["type"], "pong")
        bridge._set("reconnecting", "Lost the link to Cloudflare. Trying again.")
        with client.websocket_connect("/intercom/remote/ws") as ws:
            hello(ws, cred)
            try:
                ws.receive_text()
                check("nobody connects while the link is down", False)
            except WebSocketDisconnect as e:
                # Not 4401: that tells the phone to sign in again and it throws its saved credential away (#277).
                eq("nobody connects while the link is down, and is told to retry, not to sign in again", e.code,
                   remote.CODE_LINK_LOST)
        bridge._set("connected", "Connected to Cloudflare")

    with section("taking remote access away signs the phones out"):
        with client.websocket_connect("/intercom/remote/ws") as ws:
            hello(ws, cred)
            get(ws)
            store.set_allowed(alice.id, False, owner.id)
            ids = store.revoke_user_phones(alice.id, owner.id)
            client.portal.call(remote.drop_user, alice.id, "remote_removed")
            try:
                ws.receive_text()
                check("cut", False)
            except WebSocketDisconnect as e:
                eq("cut", e.code, 4403)
        check("the phone is signed out", bool(ids))
        r = client.post("/intercom/remote/api/sign-in", json={"username": "alice", "password": "correct horse"})
        eq("and cannot sign in again", r.status_code, 403)

with section("the mixer is a Rust engine of its own"):
    import numpy as np
    from app.modules.intercom_remote import media, mixbus
    import _buslane

    FR = mixbus.FRAME

    def level(mix, channel, frames=None):
        """Pull one 20 ms frame, after pushing `frames` ({track: value}) once: a caller's clock, 20 ms a turn."""
        for key, v in (frames or {}).items():
            mix.push(key, np.full(FR, v, np.int16))
        return int(mix.pull(channel)[-1])

    def settles(mix, channel, frames, want, tol=3):
        """Keep the clock going until the mix reads `want` (the engine holds a little audio before it plays)."""
        return wait_for(lambda: abs(level(mix, channel, frames) - want) <= tol, 5.0, 0.02)

    mix = mixbus.MixBus()
    mix.open_channel(1)
    eq("no sources is silence", int(np.abs(mix.pull(1)).sum()), 0)
    check("two tracks join the channel", mix.add_track(1, "1/a/x") and mix.add_track(1, "1/b/y"))
    check("sources are summed", settles(mix, 1, {"1/a/x": 1000, "1/b/y": 2500}, 3500))
    mix.drop_track("1/b/y")
    check("a dropped track leaves the mix", settles(mix, 1, {"1/a/x": 1000}, 1000))
    mix.add_track(1, "1/c/z")
    mix.add_track(1, "1/d/w")
    check("the sum is clipped, not wrapped", settles(mix, 1, {"1/c/z": 30000, "1/d/w": 30000}, 32767, 1))
    eq("a frame is 20 ms of 48 kHz mono int16", (len(mix.pull(1)), mix.pull(1).dtype.name), (FR, "int16"))
    mix.push("1/gone/never", np.ones(FR, np.int16))          # a late frame of a track that was never added is ignored
    mix.close_channel(1)
    eq("a closed channel is silence, not an error", int(np.abs(mix.pull(1)).sum()), 0)
    mix.open_channel(2)
    mix.open_channel(3)
    check("a track belongs to the channel it was added to", mix.add_track(2, "2/a/x") and not mix.add_track(9, "9/a/x"))
    check("the other channel stays silent", settles(mix, 3, {"2/a/x": 4000}, 0))
    check("and this one has it", settles(mix, 2, {"2/a/x": 4000}, 4000))
    full = [mix.add_track(3, f"3/p/{i}") for i in range(mixbus.LANES)]
    check("the engine has 32 lanes and refuses the rest", full.count(True) == mixbus.LANES - 1 and not full[-1],
          f"{full.count(True)} accepted")

    with section("main-bus audio reaches a channel through a link that runs in Rust"):
        main = _buslane.lane_bus(1)
        mix.close_channel(3)
        mix.close_channel(2)
        mix.open_channel(4)
        check("a feed needs a listened channel", not mix.add_feed(8, main.engine, 1))
        check("the main bus's lane 1 feeds channel 4", mix.add_feed(4, main.engine, 1, 0.0))

        def on_main(v):
            _buslane.feed(main, 1, np.full(FR, v, np.float32))
            return int(mix.pull(4)[-1])

        check("it is heard in the mix", wait_for(lambda: abs(on_main(0.1) - 3277) <= 6, 5.0, 0.02), "level not reached")
        st = mix.feed_status(4, 1)
        check("and the link carried it without losing any", st["carried"] > 0 and st["dropped"] == 0, str(st))
        mix.add_track(4, "4/a/x")

        def both():
            _buslane.feed(main, 1, np.full(FR, 0.1, np.float32))
            return level(mix, 4, {"4/a/x": 1000})

        check("beside a room's own track", wait_for(lambda: abs(both() - 4277) <= 6, 5.0, 0.02), "level not reached")
        check("a feed takes a gain", mix.add_feed(4, main.engine, 1, -20.0))
        mix.drop_track("4/a/x")
        check("-20 dB is a tenth", wait_for(lambda: abs(on_main(0.5) - 1638) <= 8, 5.0, 0.02), "gain not applied")
        mix.drop_feed(4, 1)
        eq("a dropped feed has no status", mix.feed_status(4, 1), None)
        eq("and its tap on the main bus is released", len(main.engine.status()["taps"]), 0)
        main.close()

    with section("the feed keeps flowing while Python is busy"):
        from app import audiobus
        import time as _time

        live = audiobus.Bus("fake")
        live.apply({"enabled": True, "lanes": [{"lane": 1, "source": "portaudio", "device": "Fake Mic", "channel": 0}]})
        mix.open_channel(5)
        mix.add_feed(5, live.engine, 1, 0.0)
        check("audio is flowing", wait_for(lambda: mix.feed_status(5, 1)["carried"] > 4800, 5.0, 0.02))
        before = mix.feed_status(5, 1)
        until = _time.monotonic() + 0.4
        while _time.monotonic() < until:       # Python holds its own thread (and the GIL) busy for 400 ms
            sum(range(1000))
        after = mix.feed_status(5, 1)
        check("Rust carried 400 ms of audio meanwhile", after["carried"] - before["carried"] >= 0.35 * mixbus.RATE,
              f"{after['carried'] - before['carried']} frames")
        eq("and lost none", after["dropped"], 0)
        live.close()

    import importlib.util

    if importlib.util.find_spec("av") is None:         # an optional library of the bridge, like aiortc and livekit
        print("  skip a microphone frame becomes 48 kHz mono: PyAV is not installed")
    else:
        with section("a microphone frame becomes 48 kHz mono"):
            import av

            conv = media._mono_converter()
            stereo = av.AudioFrame.from_ndarray(np.tile(np.array([[100, 300]], np.int16), (1, FR)), format="s16", layout="stereo")
            stereo.sample_rate = mixbus.RATE
            pcm = media._frame_to_mono(conv, stereo)
            eq("stereo is averaged", (len(pcm), set(pcm.tolist())), (FR, {200}))
    mix.close()

    n = media.NoMedia("why")
    eq("the stand-in says why", n.unavailable(), "why")
    check("and is never alive", not n.alive())
    live = media.LiveMedia()
    check("mixes go out and microphones come in on separate Cloudflare links (aiortc renumbers payload types on "
          "its own offers)", live.out is not live.into)
    live.out.session, live.into.session = "out1", "in1"
    eq("phones pull the mixes from the outgoing link's session", live.session, "out1")

    class _NoPerms:
        local_participant = None
    check("an SDK without participant permissions just tries to publish", media._can_publish(_NoPerms()))

from _harness import done  # noqa: E402

done()
