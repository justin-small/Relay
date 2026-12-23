"""Talkback (#93) over HTTP against the running servers (#663, #680): the admin routes, their refusals and who may use them, the settings kept, and the
module switched on and off.

Starting a real session needs a patched lane and a transcription key, so the engine itself (text, cost, restarts) is the
module's own Rust test, `native/modules/talkback/tests/talkback.rs`; here the refusals that come before a session are driven through the real server.

Run: .venv/bin/python tests/test_talkback_live.py
"""
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

TB = "/api/admin/talkback"
NO_LANE = "Pick the audio bus lane that carries the talkback mic."
CAPTURE = "The talkback lane could not be opened. Check the audio bus is on and a mic is patched to it."

with Live(config={"modules": {"talkback": {"enabled": True}}}) as relay:
    admin = relay.owner()

    with section("the page's state"):
        r = admin.get(TB)
        eq("reads", r.status_code, 200)
        state = r.json()
        eq("nothing is chosen yet", state["settings"], {"lane": 0, "backend": "", "source_language": ""})
        eq("it is stopped, and nothing was billed", (state["status"]["running"], state["status"]["billed"]), (False, {"audio_s": 0.0, "cost_usd": None}))
        eq("the lanes a mic can be on", state["max_lane"], 32)
        check("the backends to pick from are listed", {"scribe", "openai"} <= {b["id"] for b in state["backends"]}, state["backends"])
        eq("and the language", state["languages"], [{"id": "ENGLISH", "label": "English"}])
        eq("the viewer port has no routes", relay.viewer().get(TB).status_code, 404)
        eq("a member may not look", relay.user("member").get(TB).status_code, 403)

    with section("settings"):
        eq("a member may not change them", relay.user("member").put(TB + "/settings", json={"lane": 3}).status_code, 403)
        eq("an operator may not either", relay.user("operator").put(TB + "/settings", json={"lane": 3}).status_code, 403)
        eq("a body that is not an object is a 422", admin.put(TB + "/settings", json=[1]).status_code, 422)
        eq("a backend that cannot be read is a 400", admin.put(TB + "/settings", json={"backend": 5}).json(), {"error": "Pick a transcription backend from the list."})
        r = admin.put(TB + "/settings", json={"lane": 3, "backend": " OpenAI ", "source_language": "NOWHERE", "junk": 1})
        eq("saved, cleaned", (r.status_code, r.json()["settings"]), (200, {"lane": 3, "backend": "openai", "source_language": ""}))
        eq("and kept", admin.get(TB).json()["settings"]["lane"], 3)

    with section("a start that cannot go ahead says why"):
        operator = relay.user("operator")
        eq("an operator may look", operator.get(TB).status_code, 200)
        admin.put(TB + "/settings", json={"lane": 0})
        r = admin.post(TB + "/start")
        eq("no lane", (r.status_code, r.json()), (409, {"error": NO_LANE, "key": "no_lane"}))
        eq("the sentence is in the status", admin.get(TB).json()["status"]["error"], NO_LANE)
        admin.put(TB + "/settings", json={"lane": 3, "backend": "openai"})
        r = admin.post(TB + "/start")
        eq("no key", (r.status_code, r.json()["key"]), (409, "no_key"))
        eq("it names the key", r.json()["error"], "No OpenAI API key set. Add one in the admin panel.")
        eq("the connection test says the same", admin.post("/api/admin/modules/talkback/test").json(), {"ok": False, "detail": "No OpenAI API key set. Add one in the admin panel."})
        eq("an operator may press Stop", operator.post(TB + "/stop").status_code, 200)
        eq("and Restart, which starts nothing that is stopped", operator.post(TB + "/restart").json()["status"]["running"], False)
        eq("a member may not", relay.user("member").post(TB + "/start").status_code, 403)

    with section("more than one lane (#842)"):
        r = admin.get(TB).json()
        eq("the old one-lane config is one lane named Talkback", [(x["id"], x["name"]) for x in r["talk_lanes"]], [("talkback", "Talkback")])
        eq("the cap and the cost are shown", sorted(r["limits"]), ["cost_per_hour", "max_lanes", "max_sessions", "running"])
        r = admin.put(TB + "/settings", json={"lanes": [{"name": "Production", "lane": 3, "backend": "openai"}, {"name": "Audio", "lane": 4, "backend": "openai"}]})
        eq("two lanes are saved", (r.status_code, [(x["id"], x["settings"]["lane"]) for x in r.json()["talk_lanes"]]), (200, [("talkback", 3), ("lane-2", 4)]))
        eq("the first is what an older page reads", r.json()["settings"]["lane"], 3)
        r = admin.put(TB + "/settings", json={"lanes": [{"id": "a", "lane": 5, "backend": "openai"}, {"id": "b", "lane": 5, "backend": "openai"}]})
        eq("two lanes on one bus lane need confirming", (r.status_code, r.json()["key"]), (409, "lane_shared"))
        r = admin.post(TB + "/lanes/lane-2/start")
        eq("a lane starts alone and says why not", (r.status_code, r.json()["key"]), (409, "no_key"))
        eq("a lane that is not there is a 404", admin.post(TB + "/lanes/nowhere/start").status_code, 404)
        eq("an operator may stop one", relay.user("operator").post(TB + "/lanes/lane-2/stop").status_code, 200)
        eq("a member may not", relay.user("member").post(TB + "/lanes/lane-2/stop").status_code, 403)
        admin.put(TB + "/settings", json={"lanes": [{"id": "talkback", "lane": 3, "backend": "openai"}]})

    with section("the reading page on the viewer port (#97)"):
        reader = relay.viewer()
        feed = "/stream?stream=talkback"
        eq("no PIN: no page", reader.get("/talkback").status_code, 404)
        eq("and no stream", reader.get(feed).status_code, 403)
        eq("an operator may not set the PIN", relay.user("operator").put(TB + "/pin", json={"pin": "246810"}).status_code, 403)
        eq("a short PIN is refused", admin.put(TB + "/pin", json={"pin": "1234"}).status_code, 400)
        eq("the Owner sets it", admin.put(TB + "/pin", json={"pin": "246810"}).json(), {"pin_set": True})
        page = reader.get("/talkback")
        eq("the page is there", page.status_code, 200)
        policy = page.headers.get("content-security-policy", "")
        check("with a policy that runs only Relay's own scripts", "default-src 'self'" in policy and "script-src 'self';" in policy, policy)
        for path in ("/", "/transcription"):
            check(f"{path} does not link to it", "talkback" not in reader.get(path).text.lower())
        check("nor is it listed with the feeds", "talkback" not in reader.get("/api/targets").text.lower())
        saved = relay.config_path.read_text(encoding="utf-8")
        check("the PIN is not in the config file", "246810" not in saved and "argon2" not in saved)
        eq("still no stream without it", reader.get(feed).status_code, 403)
        eq("a wrong PIN", reader.post("/talkback/api/unlock", json={"pin": "000000"}).status_code, 401)
        eq("the right one", reader.post("/talkback/api/unlock", json={"pin": "246810"}).status_code, 200)
        with reader.stream("GET", feed) as live:
            eq("the stream opens with the cookie", live.status_code, 200)
            lines = live.iter_lines()
            check("and says what it is", '"type":"catchup"' in next(lines))
            admin.put(TB + "/pin", json={"pin": "135791"})
            rest = list(lines)   # ends because the server ends it; a stream left open would time the read out
            check("a new PIN ends it", all('"type":"line"' not in x for x in rest), rest)
        eq("and the old cookie is no good", reader.get(feed).status_code, 403)
        failed = [e for e in admin.get("/api/admin/audit").json()["entries"] if e["action"] == "talkback.pin_failed"]
        eq("the wrong PIN is in the audit log", len(failed), 1)

    with section("the audit trail"):
        actions = [e["action"] for e in admin.get("/api/admin/audit").json()["entries"]]
        check("each change is recorded", actions.count("talkback.settings") >= 3 and "talkback.stop" in actions and "talkback.restart" in actions, actions)
        check("a refused start is not", "talkback.start" not in actions, actions)

    with section("switched off"):
        eq("the Owner switches it off", admin.post("/api/admin/modules/talkback", json={"enabled": False}).status_code, 200)
        eq("off at once: the routes and the reading page are gone", (admin.get(TB).status_code, relay.viewer().get("/talkback").status_code), (404, 404))

    # The one restart among the live module tests: the others switch a running server, this one shows the switch is saved.
    with section("the switch is kept over a restart"):
        relay.restart_server()
        admin = relay.owner()
        eq("still off, though the config it began with had it on", admin.get(TB).status_code, 404)
        eq("switched on again, it answers at once", (admin.post("/api/admin/modules/talkback", json={"enabled": True}).status_code, admin.get(TB).status_code), (200, 200))

done()
