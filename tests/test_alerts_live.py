"""Alerts (#121) over HTTP against the running servers (#663): buttons and their validation, sending and acknowledging,
a panel that sends, sign-in required (#175), stage messages (#214), levels (#215), replies (#216) and the history (#217).

The black-box half of tests/test_alerts.py, against the Rust alerts and panels (#660). The checks that
need a clock the test moves (auto-stop, the double tap), the open panel and screen streams and the app's in-process
listeners stay there, and in native/relay-show's own tests, until the app is removed (#665).

Run: .venv/bin/python tests/test_alerts_live.py
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, wait_for  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()


def pid(n: int) -> str:
    return f"{n:032x}"


def row(state: dict, name: str) -> dict:
    return next(b for b in state["buttons"] if b["name"] == name)


with Live() as relay:
    admin = relay.owner()
    viewer = relay.viewer()

    def checkin(n: int, name: str) -> None:
        r = viewer.post("/api/panels/checkin", json={"id": pid(n), "name": name, "version": "0.5.0",
                                                     "scripts": ["latin"], "feeds": [{"stream": "alert"}]})
        assert r.status_code == 200, r.text

    def settings() -> dict:
        return admin.get("/api/admin/alerts").json()["alerts"]

    def button(name: str) -> dict:
        return next(b for b in settings()["buttons"] if b["name"] == name)

    def alert_id_on(screen: str) -> str | None:
        """The id of the alert running for `screen`: a screen that opens mid-alert is sent it first (the way a panel is)."""
        with relay.client(relay.viewer_url, timeout=5).stream("GET", "/api/alerts/screen", params={"name": screen}) as stream:
            for line in stream.iter_lines():
                if line.startswith("data: "):
                    frame = json.loads(line[len("data: "):])
                    if frame.get("type") == "alert":
                        return frame["id"]
        return None

    def save(body: dict):
        return admin.post("/api/admin/alerts", json=body)

    with section("settings"):
        checkin(1, "Booth")
        checkin(2, "Wedge L")
        checkin(3, "Wedge R")
        eq("defaults: two minutes, no buttons", settings(),
           {"auto_stop_s": 120, "buttons": [], "require_signin": False,
            "messages": {"presets": [], "free": {"panels": [], "screens": [], "level": "info"}, "message_s": 10, "banner_s": 300},
            "replies": []})
        eq("the viewer port has no admin route", viewer.get("/api/admin/alerts").status_code, 404)
        bad = [
            ({"auto_stop_s": 10, "buttons": []}, "auto-stop"),
            ({"auto_stop_s": 120, "buttons": [{"name": "", "panels": [pid(1)]}]}, "needs a name"),
            ({"auto_stop_s": 120, "buttons": [{"name": "A", "panels": [], "screens": []}]}, "flashes nothing"),
            ({"auto_stop_s": 120, "buttons": [{"name": "A", "panels": [pid(1)]}, {"name": "a", "panels": [pid(2)]}]}, "two buttons"),
            ({"auto_stop_s": 120, "buttons": [{"name": "A", "panels": ["nope"]}]}, "panel ids"),
        ]
        for body, words in bad:
            r = save(body)
            check(f"refused: {words}", r.status_code == 400 and words in r.json()["detail"], r.text)
        r = save({"auto_stop_s": 60, "buttons": [
            {"name": " FOH  booth ", "panels": [pid(1)], "screens": ["Booth TV", "booth tv"]},
            {"name": "Everyone on stage", "panels": [pid(2), pid(3)]}]})
        eq("saved", r.status_code, 200)
        saved = r.json()["alerts"]
        eq("names are tidied, screens kept once", (saved["buttons"][0]["name"], saved["buttons"][0]["screens"]), ("FOH booth", ["Booth TV"]))
        eq("a button with no icon gets the bell", saved["buttons"][0]["icon"], "bell")
        r = save({"auto_stop_s": 60, "buttons": [{"name": "A", "panels": [pid(1)], "icon": "trumpet"}]})
        check("an unknown icon is refused", r.status_code == 400 and "icon" in r.json()["detail"], r.text)
        r = save({"auto_stop_s": 60, "buttons": [
            {"id": saved["buttons"][0]["id"], "name": "FOH booth", "icon": "headphones", "panels": [pid(1)], "screens": ["Booth TV"]},
            {"id": saved["buttons"][1]["id"], "name": "Everyone on stage", "icon": "people", "panels": [pid(2), pid(3)]}]})
        eq("icons are kept", [b["icon"] for b in r.json()["alerts"]["buttons"]], ["headphones", "people"])
        check("each button gets an id", all(len(b["id"]) == 8 for b in saved["buttons"]))
        foh, stage = button("FOH booth"), button("Everyone on stage")

    with section("sending, acknowledging and cancelling"):
        r = viewer.post(f"/api/alerts/{foh['id']}/send", json={"from": "Drums\n\x07"})
        eq("send answers with the state", (r.status_code, row(r.json(), "FOH booth")["state"]), (200, "on"))
        eq("the sender's name is tidied", row(r.json(), "FOH booth")["from"], "Drums")
        eq("the state carries the icon and the time left", (row(r.json(), "FOH booth")["icon"], row(r.json(), "FOH booth")["ends_in_s"]), ("headphones", 60))
        eq("an unknown button is a 404", viewer.post("/api/alerts/ffffffff/send", json={}).status_code, 404)
        aid = alert_id_on("Booth TV")
        check("a screen that opens mid-alert is told it, with an id", bool(aid), aid)
        r = viewer.post("/api/alerts/ack", json={"id": aid, "panel": pid(2)})
        eq("a panel the button does not flash cannot acknowledge", r.status_code, 403)
        r = viewer.post("/api/alerts/ack", json={"id": aid, "screen": "Lobby"})
        eq("nor can another screen", r.status_code, 403)
        r = viewer.post("/api/alerts/ack", json={"id": aid, "screen": "BOOTH tv"})
        eq("the screen acknowledges", r.json(), {"ok": True, "state": "seen", "seen_on": "Booth TV", "reply": ""})
        r = viewer.post("/api/alerts/ack", json={"id": aid, "panel": pid(1)})
        eq("a second tap changes nothing", r.json()["seen_on"], "Booth TV")
        eq("a bad id is refused", viewer.post("/api/alerts/ack", json={"id": "x"}).status_code, 400)

        r = viewer.post(f"/api/alerts/{stage['id']}/send", json={"panel": pid(1), "from": "ignored"})
        eq("a panel is named as Relay names it", row(r.json(), "Everyone on stage")["from"], "Booth")
        eq("an unknown panel cannot send", viewer.post(f"/api/alerts/{stage['id']}/send", json={"panel": pid(99)}).status_code, 404)
        r = viewer.post(f"/api/alerts/{stage['id']}/cancel")
        eq("cancel stops it", row(r.json(), "Everyone on stage")["state"], "cancelled")
        eq("an oversized body is refused", viewer.post(f"/api/alerts/{stage['id']}/send", content=b"{" + b" " * 600 + b"}").status_code, 413)

    with section("panel feed and routes"):
        r = admin.post(f"/api/admin/panels/{pid(1)}", json={"feeds": [{"stream": "alert"}, {"stream": "transcription"}]})
        eq("the Alert feed can be set", r.json()["set_feeds"], [{"stream": "alert"}, {"stream": "transcription"}])
        eq("/alert is on the viewer port", viewer.get("/alert").status_code, 200)
        check("/screen?alert= names the screen", 'data-alert="Booth TV"' in viewer.get("/screen?alert=Booth%20TV").text)
        eq("a screen stream needs a name", viewer.get("/api/alerts/screen").status_code, 400)

    with section("levels"):
        lbody = {"auto_stop_s": 60, "require_signin": False, "buttons": [
            {"name": "Info", "panels": [pid(1)], "level": "info"},
            {"name": "Attn", "panels": [pid(1)], "level": "attention"},
            {"name": "Old", "panels": [pid(1)]}],
            "messages": {"presets": [{"text": "Soft", "panels": [pid(1)]}, {"text": "Loud", "panels": [pid(1)], "level": "urgent"}],
                         "free": {"panels": [pid(1)], "level": "attention"}, "message_s": 10, "banner_s": 60}}
        r = save(lbody)
        eq("saved with levels", r.status_code, 200)
        got = r.json()["alerts"]
        eq("a button's level is kept, and urgent is the default", [b["level"] for b in got["buttons"]], ["info", "attention", "urgent"])
        eq("a message's level is kept, and info is the default",
           ([p["level"] for p in got["messages"]["presets"]], got["messages"]["free"]["level"]), (["info", "urgent"], "attention"))
        eq("the admin page is told the levels", r.json()["levels"], ["info", "attention", "urgent"])
        for label, bad_body in [("button", {**lbody, "buttons": [{"name": "X", "panels": [pid(1)], "level": "loud"}]}),
                                ("preset", {**lbody, "messages": {"presets": [{"text": "X", "panels": [pid(1)], "level": 3}]}}),
                                ("typed words", {**lbody, "messages": {"presets": [], "free": {"level": "red"}}})]:
            r = save(bad_body)
            check(f"refused: a {label} with an unknown level", r.status_code == 400 and "level" in r.json()["detail"], r.text)
        info = button("Info")
        eq("an unknown level is refused", viewer.post(f"/api/alerts/{info['id']}/send", json={"from": "D", "level": "nope"}).status_code, 400)
        eq("a sender can pick another level for one alert", viewer.post(f"/api/alerts/{info['id']}/send", json={"from": "D", "level": "urgent"}).status_code, 200)
        viewer.post(f"/api/alerts/{info['id']}/cancel", json={})

    with section("stage messages"):
        body = {"auto_stop_s": 60, "require_signin": False,
                "buttons": [{k: b[k] for k in ("id", "name", "icon", "panels", "screens", "stage")} for b in settings()["buttons"]]}
        for msgs, words in [
            ({"presets": [{"text": "", "panels": [pid(1)]}]}, "needs words"),
            ({"presets": [{"text": "Wrap up", "panels": [], "screens": []}]}, "goes nowhere"),
            ({"presets": [{"text": "Wrap up", "panels": ["nope"]}]}, "panel ids"),
            ({"presets": [{"text": "Wrap up", "panels": [pid(1)], "banner": "yes"}]}, "banner"),
            ({"presets": [], "message_s": 1}, "a message stays"),
            ({"presets": [], "banner_s": 99999}, "a banner stays"),
            ({"presets": [], "free": {"panels": ["x"]}}, "panel ids"),
        ]:
            r = save({**body, "messages": msgs})
            check(f"refused: {words}", r.status_code == 400 and words in r.json()["detail"], r.text)
        r = save({**body, "messages": {
            "presets": [{"text": " Wrap   up ", "panels": [pid(1), pid(2)], "screens": ["Booth TV"]},
                        {"text": "Mic 2 is off", "banner": True, "panels": [pid(2)]}],
            "free": {"panels": [pid(1)], "screens": []}, "message_s": 10, "banner_s": 60}})
        eq("saved with stage messages", r.status_code, 200)
        msgs = r.json()["alerts"]["messages"]
        eq("preset words are tidied and each gets an id",
           ([p["text"] for p in msgs["presets"]], all(len(p["id"]) == 8 for p in msgs["presets"])), (["Wrap up", "Mic 2 is off"], True))
        wrap, mic = msgs["presets"]
        eq("a save without `messages` keeps them", len(save(body).json()["alerts"]["messages"]["presets"]), 2)
        eq("a preset is sent", viewer.post("/api/alerts/messages/send", json={"preset": wrap["id"], "from": "Drums"}).status_code, 200)
        r = viewer.post("/api/alerts/messages/send", json={"preset": mic["id"], "from": "FOH"})
        live = r.json()["live"]
        check("a banner shows live", any(m["text"] == "Mic 2 is off" for m in live), live)
        r = viewer.post("/api/alerts/messages/clear", json={"id": live[0]["id"]})
        eq("anyone can clear one", r.status_code, 200)
        r = viewer.post("/api/alerts/messages/send", json={"text": "  Hello   band ", "banner": True, "from": "FOH"})
        eq("typed words go to the typed-message targets", (r.status_code, any(m["text"] == "Hello band" for m in r.json()["live"])), (200, True))
        eq("empty words are refused", viewer.post("/api/alerts/messages/send", json={"text": "   "}).status_code, 400)
        eq("an unknown preset is refused", viewer.post("/api/alerts/messages/send", json={"preset": "00000000"}).status_code, 404)
        eq("an unknown message level is refused", viewer.post("/api/alerts/messages/send", json={"text": "hey", "level": "x"}).status_code, 400)
        viewer.post("/api/alerts/messages/send", json={"text": "x" * 300})
        check("long words are cut", all(len(m["text"]) <= 200 for m in viewer.post("/api/alerts/messages/clear", json={}).json().get("live", [])))
        viewer.post("/api/alerts/messages/clear", json={})
        save({**body, "messages": {"presets": [], "free": {"panels": [], "screens": []}}})
        eq("typed words are refused when there is nowhere to send them", viewer.post("/api/alerts/messages/send", json={"text": "Hi"}).status_code, 403)

    with section("replies"):
        rbody = {"auto_stop_s": 60, "require_signin": False, "replies": ["On my way", " Can't  right now ", "on my way"],
                 "buttons": [{"name": "Rep", "panels": [pid(1)], "screens": ["Booth TV"]}]}
        eq("a repeated reply is refused", save(rbody).status_code, 400)
        for bad_replies, words in ((["x"] * 7, "at most 6"), (["a" * 25], "at most 24"), ([""], "needs words"), ("nope", "list of words")):
            r = save({**rbody, "replies": bad_replies})
            check(f"refused: {words}", r.status_code == 400 and words in r.json()["detail"], r.text)
        rbody["replies"] = ["On my way", " Can't  right now "]
        r = save(rbody)
        eq("replies saved, tidied", (r.status_code, r.json()["alerts"]["replies"]), (200, ["On my way", "Can't right now"]))
        eq("saving buttons alone keeps the replies", (save({"auto_stop_s": 60, "buttons": rbody["buttons"]}).status_code, settings()["replies"]),
           (200, ["On my way", "Can't right now"]))
        rid = button("Rep")["id"]
        viewer.post(f"/api/alerts/{rid}/send", json={"from": "Drums"})
        aid = alert_id_on("Booth TV")
        r = viewer.post("/api/alerts/ack", json={"id": aid, "screen": "Booth TV", "reply": "Nope nope"})
        eq("a reply not on the list is refused and nothing ends", r.status_code, 400)
        r = viewer.post("/api/alerts/ack", json={"id": aid, "screen": "Booth TV", "reply": "on my WAY"})
        eq("a reply is matched to the list", r.json(), {"ok": True, "state": "seen", "seen_on": "Booth TV", "reply": "On my way"})

    with section("history"):
        r = admin.get("/api/admin/alerts/history?limit=2")
        eq("admin reads it, with a page cursor", (r.status_code, len(r.json()["entries"]), r.json()["more"]), (200, 2, True))
        e = r.json()["entries"][0]
        # History is written off the request, so the row can be a moment behind the ack.
        e = wait_for(lambda: next((x for x in admin.get("/api/admin/alerts/history?limit=50").json()["entries"]
                                   if x["kind"] == "alert" and x["name"] == "Rep" and x["reply"] == "On my way"), None))
        eq("an ended alert is a row with who, where and the reply", (e["sender"], e["outcome"], e["seen_on"]), ("Drums", "seen", "Booth TV"))
        first = r.json()["entries"][-1]["id"]
        eq("and pages older", admin.get(f"/api/admin/alerts/history?limit=2&before={first}").json()["entries"][0]["id"] < first, True)
        eq("the viewer port has no history", viewer.get("/api/admin/alerts/history").status_code, 404)

    with section("testing a screen from the Alerts page"):
        eq("a screen that is not open takes nothing", admin.post("/api/admin/alerts/test", json={"screen": "Nowhere"}).json(), {"ok": True, "delivered": 0})
        eq("a panel with no stream takes nothing", admin.post("/api/admin/alerts/test", json={"panel": pid(99)}).json()["delivered"], 0)
        r = admin.post("/api/admin/alerts/test", json={"panel": "nope"})
        eq("no panel or screen is refused with a fixed sentence", (r.status_code, r.json()["detail"]), (400, "say which panel or screen to test"))
        eq("the viewer port cannot test", viewer.post("/api/admin/alerts/test", json={"screen": "Lobby"}).status_code, 404)

    with section("sign-in required (#175)"):
        mon_body = {"auto_stop_s": 60, "require_signin": True, "buttons": [{"name": "Monitors", "panels": [pid(1)]}, {"name": "Singers", "panels": [pid(2)]}]}
        r = save({**mon_body, "require_signin": "yes"})
        check("require_signin must be true or false", r.status_code == 400 and "sign-in" in r.json()["detail"], r.text)
        r = save(mon_body)
        eq("sign-in can be required", (r.status_code, r.json()["alerts"]["require_signin"]), (200, True))
        mon = button("Monitors")
        anon = relay.anonymous()
        eq("a phone on the viewer port cannot send", viewer.post(f"/api/alerts/{mon['id']}/send", json={"from": "Drums"}).status_code, 401)
        eq("a signed-out phone on the operator port cannot send", anon.post(f"/api/alerts/{mon['id']}/send", json={"from": "Drums"}).status_code, 401)
        eq("nor stop an alert", anon.post(f"/api/alerts/{mon['id']}/cancel").status_code, 401)
        eq("a phone cannot show a stage message", viewer.post("/api/alerts/messages/send", json={"from": "Drums", "text": "Slow down"}).status_code, 401)
        eq("nor take one down", anon.post("/api/alerts/messages/clear", json={}).status_code, 401)
        eq("a phone naming a panel that never checked in is refused", viewer.post(f"/api/alerts/{mon['id']}/send", json={"panel": "0" * 32}).status_code, 404)
        eq("a panel still sends from the viewer port", viewer.post(f"/api/alerts/{mon['id']}/send", json={"panel": pid(1)}).status_code, 200)
        viewer.post(f"/api/alerts/{mon['id']}/cancel")
        member = relay.user("member", "singer")
        r = member.get("/alert")
        check("a member opens /alert named by its account", r.status_code == 200 and 'data-account="Singer"' in r.text and 'id="nameForm"' not in r.text, r.status_code)
        singers = button("Singers")
        r = member.post(f"/api/alerts/{singers['id']}/send", json={"from": "Somebody else"})
        eq("a member sends as its account, whatever `from` says",
           (r.status_code, row(r.json(), "Singers")["state"], row(r.json(), "Singers")["from"]), (200, "on", "Singer"))
        eq("a member is refused the admin API", member.get("/api/admin/alerts").status_code, 403)
        save({**mon_body, "require_signin": False})
        eq("with sign-in off, /alert is the viewer page again", viewer.get("/alert").status_code, 200)

done()
