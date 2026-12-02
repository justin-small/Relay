"""Talkback (#93) over HTTP against the running servers (#663, #680): the admin routes, their refusals and who may use them, the settings kept, and the
module switched on and off.

The black-box half of tests/test_talkback.py, against the Rust module (served while the Rust server runs the captions, `--rust-captions`, which need the
audio bus, `--rust-audio`). Starting a real session needs a patched lane and a transcription key, so the engine itself (text, cost, restarts) is the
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

with Live(config={"modules": {"talkback": {"enabled": True}}}, env={"RELAY_RUST_AUDIO": "1", "RELAY_RUST_CAPTIONS": "1"}) as relay:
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

    with section("the audit trail"):
        actions = [e["action"] for e in admin.get("/api/admin/audit").json()["entries"]]
        check("each change is recorded", actions.count("talkback.settings") >= 3 and "talkback.stop" in actions and "talkback.restart" in actions, actions)
        check("a refused start is not", "talkback.start" not in actions, actions)

    with section("switched off"):
        eq("the Owner switches it off", admin.post("/api/admin/modules/talkback", json={"enabled": False}).status_code, 200)
        relay.restart_server()  # the switch route is still the app's; the Rust server reads the saved switch when it starts
        eq("it answers 404 when off", admin.get(TB).status_code, 404)

done()
