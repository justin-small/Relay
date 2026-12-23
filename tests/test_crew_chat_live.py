"""Crew team chat (#230) over HTTP against the running servers (#663): a team channel and a channel per crew role, who may
post and read where, deleting, the rate limit and quiet notifications that are off until chosen.

The open phones' live feed and notifications through a push service of the test's are in the Crew module's own tests,
`native/modules/crew/tests/routes.rs`.

Run: .venv/bin/python tests/test_crew_chat_live.py
"""
from __future__ import annotations

import sqlite3
import sys
from contextlib import closing
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

with Live(config={"modules": {"crew": {"enabled": True}}}) as relay:
    admin = relay.owner()
    booth = relay.user("operator", "booth")
    cam1, cam2, aud = relay.user("member", "cam1"), relay.user("member", "cam2"), relay.user("member", "audio")
    anon, viewer_port = relay.anonymous(), relay.viewer()
    ids = {u["username"]: u["id"] for u in admin.get("/api/admin/users").json()["users"]}
    for name, role in (("cam1", "Camera 1"), ("cam2", "camera  1"), ("audio", "Audio")):
        admin.put(f"/api/admin/crew/people/{ids[name]}/role", json={"crew_role": role})

    def ch(c):
        return [(x["id"], x["title"]) for x in c.get("/crew/api/chat/channels").json()["channels"]]

    def send(c, channel, body):
        return c.post("/crew/api/chat/send", json={"channel": channel, "body": body})

    def hist(c, channel, after=None):
        return c.get("/crew/api/chat/history", params={"channel": channel, **({"after": after} if after else {})})

    with section("channels"):
        eq("team and your own role", ch(cam1), [("team", "Team"), ("role:camera 1", "Camera 1")])
        eq("the same role in other letters is the same channel", ch(cam2), [("team", "Team"), ("role:camera 1", "camera 1")])
        eq("another role, another channel", ch(aud), [("team", "Team"), ("role:audio", "Audio")])
        eq("a moderator sees every role in use", sorted(i for i, _ in ch(booth)), ["role:audio", "role:camera 1", "team"])
        eq("signed out cannot", anon.get("/crew/api/chat/channels").status_code, 401)
        eq("the viewer port has none of it", viewer_port.get("/crew/api/chat/channels").status_code, 404)

    with section("posting"):
        r = send(cam1, "team", "Anyone have a spare battery?")
        eq("a member posts to the team", (r.status_code, r.json()["message"]["author"], r.json()["message"]["role"]), (200, "Cam1", "Camera 1"))
        eq("to their own role channel", send(cam1, "role:camera 1", "Check shot 3").status_code, 200)
        eq("not to another role's channel", send(cam1, "role:audio", "hi").status_code, 403)
        eq("nor to one that does not exist", send(cam1, "nope", "hi").status_code, 403)
        eq("a moderator may post in any role channel", send(booth, "role:audio", "Soundcheck at 8").status_code, 200)
        eq("empty is refused", send(cam1, "team", "   ").status_code, 400)
        eq("too long is refused", send(cam1, "team", "x" * 501).status_code, 400)
        eq("a control character is refused", send(cam1, "team", "a\x00b").status_code, 400)
        eq("signed out cannot post", send(anon, "team", "hi").status_code, 401)

    with section("a resend is not posted twice (MOB-05)"):
        keyed = {"channel": "role:audio", "body": "once", "key": "k-1"}
        first_try = aud.post("/crew/api/chat/send", json=keyed)
        again = aud.post("/crew/api/chat/send", json=keyed)
        eq("the repeat answers with the first message", (again.status_code, again.json()["message"]["id"]), (200, first_try.json()["message"]["id"]))
        eq("and only one is there", [m["body"] for m in hist(aud, "role:audio").json()["messages"]].count("once"), 1)

    with section("reading"):
        eq("the team reads the team channel", [m["body"] for m in hist(aud, "team").json()["messages"]], ["Anyone have a spare battery?"])
        eq("a role channel is private to its role", hist(aud, "role:camera 1").status_code, 403)
        eq("the role reads its own", [m["body"] for m in hist(cam2, "role:camera 1").json()["messages"]], ["Check shot 3"])
        eq("a moderator reads any", hist(booth, "role:camera 1").status_code, 200)
        first = hist(cam1, "team").json()["messages"][0]["id"]
        send(cam1, "team", "second")
        eq("only what is newer than an id", [m["body"] for m in hist(cam1, "team", first).json()["messages"]], ["second"])

    with section("deleting"):
        mine = send(cam1, "team", "oops").json()["message"]["id"]
        eq("a member may not delete another's", aud.delete(f"/crew/api/chat/message/{mine}").status_code, 403)
        eq("the author may", cam1.delete(f"/crew/api/chat/message/{mine}").status_code, 200)
        theirs = send(cam1, "team", "rude").json()["message"]["id"]
        eq("a moderator may delete anyone's", booth.delete(f"/crew/api/chat/message/{theirs}").status_code, 200)
        eq("gone twice is not found", booth.delete(f"/crew/api/chat/message/{theirs}").status_code, 404)

    with section("reporting and blocking"):
        bad = send(cam2, "team", "something unkind").json()["message"]["id"]

        def seen(c):
            return [m for m in hist(c, "team").json()["messages"] if m["id"] == bad]

        eq("a member reports another's", (aud.post(f"/crew/api/chat/report/{bad}").status_code, aud.post(f"/crew/api/chat/report/{bad}").status_code), (200, 200))
        eq("not their own", cam2.post(f"/crew/api/chat/report/{bad}").status_code, 400)
        eq("nor one that is not there", aud.post("/crew/api/chat/report/999999").status_code, 404)
        eq("a moderator sees it was reported, once a person", seen(booth)[0].get("reports"), 1)
        eq("others are not told", "reports" in seen(aud)[0], False)
        eq("a member cannot clear a report", aud.delete(f"/crew/api/chat/report/{bad}").status_code, 403)
        eq("a moderator can", (booth.delete(f"/crew/api/chat/report/{bad}").status_code, "reports" in seen(booth)[0]), (200, False))
        eq("blocking takes their words away", (aud.post(f"/crew/api/chat/block/{bad}").status_code, seen(aud)), (200, []))
        eq("only from the one who blocked", len(seen(cam1)), 1)
        eq("the list says who", aud.get("/crew/api/chat/blocks").json()["blocked"], [{"user_id": ids["cam2"], "name": "Cam2"}])
        eq("unblocking brings them back", (aud.delete(f"/crew/api/chat/block/{ids['cam2']}").status_code, len(seen(aud))), (200, 1))
        eq("signed out cannot report", anon.post(f"/crew/api/chat/report/{bad}").status_code, 401)

    with section("words the church does not allow"):
        setup = {"name": "Crew", "show_plan": True, "geofence": None}
        eq("must be a list", admin.post("/api/admin/crew", json={**setup, "chat_words": "darn"}).status_code, 400)
        eq("saved trimmed, once each", admin.post("/api/admin/crew", json={**setup, "chat_words": [" darn ", "darn", "", "oh  no"]}).json()["chat_words"], ["darn", "oh no"])
        eq("refused whole, whatever the case", [send(aud, "team", t).status_code for t in ("Darn!", "well oh, no")], [400, 400])
        eq("part of a longer word is fine", send(aud, "team", "darning socks").status_code, 200)

    with section("quiet notifications"):
        eq("off until chosen", [c["push"] for c in cam1.get("/crew/api/chat/channels").json()["channels"]], [False, False])
        eq("a channel you cannot read cannot be turned on", cam1.put("/crew/api/chat/push", json={"channel": "role:audio", "on": True}).status_code, 400)
        eq("turn the team on", [c["push"] for c in cam1.put("/crew/api/chat/push", json={"channel": "team", "on": True}).json()["channels"]], [True, False])
        eq("a non-boolean is refused", cam1.put("/crew/api/chat/push", json={"channel": "team", "on": "yes"}).status_code, 400)
        cam1.put("/crew/api/chat/push", json={"channel": "team", "on": False})
        eq("and off again", [c["push"] for c in cam1.get("/crew/api/chat/channels").json()["channels"]], [False, False])

    with section("a message is text"):
        writer = relay.user("member", "writer")      # cam1 has posted a lot in the last ten seconds
        eq("stored as typed", send(writer, "team", "<b>hi</b>").json()["message"]["body"], "<b>hi</b>")
        script = admin.get("/static/modules/crew/chat.js")
        check("the chat's script sets words as text", script.status_code == 200 and "innerHTML" not in script.text, script.status_code)

    with section("old messages go when the next is posted"):
        old = relay.user("member", "keeper")
        with closing(sqlite3.connect(next(Path(relay.home).rglob("relay.db")))) as db, db:
            db.executemany("insert into crew_chat_messages (channel, user_id, author, role, body, created_at) "
                           "values ('team', 1, 'Old', '', ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?))",
                           [("a month and a day old", "-31 days"), ("not quite a month old", "-29 days")])
        send(old, "team", "today's")
        bodies = [m["body"] for m in hist(old, "team").json()["messages"]]
        eq("the one past thirty days is gone, the younger one kept",
           ("a month and a day old" in bodies, "not quite a month old" in bodies), (False, True))

    with section("a few at a time (last: the limit is per person and lasts ten seconds)"):
        flood = relay.user("member", "talker")
        codes = [send(flood, "team", f"r{i}").status_code for i in range(7)]
        check("a sixth in ten seconds is refused", codes[:5] == [200] * 5 and 429 in codes[5:], codes)

done()
