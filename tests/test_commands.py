"""The command list (#324) of the running server: every command says what it does, who may run it and how risky it is, its route is
there and refuses a viewer, and a switched-off module's commands are not listed."""

import re

from _harness import check, done, eq, section
from _live import Live, skip_without_server

skip_without_server()

MODULES = [
    "audio_mixers", "blackmagic", "button_surface", "cameras", "crew", "dante", "intercom", "lighting", "ndi", "obs",
    "parent_paging", "planning_center", "propresenter", "reaper", "signage", "song_key", "talkback", "youtube",
]
CORE = [
    "captions.start", "captions.stop", "captions.target", "captions.source_language", "captions.translation", "captions.font_size",
    "alerts.raise", "alerts.message", "alerts.send_text", "panels.lyrics", "panels.captions", "panels.language", "panels.reboot",
    "boards.page", "screens.flash", "schedules.enable",
]
SOME = [
    "propresenter.next_slide", "propresenter.clear", "planning_center.live_next", "planning_center.pick_plan", "obs.scene",
    "obs.stream", "blackmagic.cut", "reaper.record", "lighting.press", "cameras.preset", "audio_mixers.scene", "signage.playlist",
    "parent_paging.clear_all", "intercom.mute_all", "talkback.start", "dante.subscribe", "ndi.route", "song_key.send",
    "youtube.send_link", "button_surface.press", "crew.notify",
]


def listed(relay):
    reply = relay.owner().get("/api/admin/commands")
    eq("the list is served", reply.status_code, 200)
    return {c["id"]: c for c in reply.json()["commands"]}


def sample(arg):
    return {"integer": arg.get("min", 1), "number": 0, "boolean": True, "list": []}.get(
        arg["type"], (arg.get("allowed") or ["x"])[0]
    )


def asked(client, command):
    """What the command's route answers to `client`, sent every argument the command has."""
    path = re.sub(r"\{[^}]+\}", "1", command["route"]["path"])
    body = {a["name"]: sample(a) for a in command["args"] if "{" + a["name"] + "}" not in command["route"]["path"]}
    return client.request(command["route"]["method"], path, json=body).status_code


with section("every module on"):
    with Live(config={"modules": {m: {"enabled": True} for m in MODULES}}) as relay:
        commands = listed(relay)
        eq("core's commands are listed", [i for i in CORE if i not in commands], [])
        eq("modules' commands are listed", [i for i in SOME if i not in commands], [])
        eq("every command has a description", [i for i, c in commands.items() if not c["description"].strip()], [])
        eq("every command has a risk", [i for i, c in commands.items() if c["risk"] not in ("safe", "confirm", "blocked")], [])
        # The owner holds every permission there is, so a command the owner may not run names none of them.
        eq("every command has a real permission", [i for i, c in commands.items() if c["risk"] != "blocked" and not c["allowed"]], [])
        bad = [i for i, c in commands.items() for a in c["args"] if not a["description"].strip() or not a["type"]]
        eq("every argument is described and typed", bad, [])
        # A read (a GET with nothing to fill in) is a route that answers: not one that is missing or wants another method.
        reads = {i: c for i, c in commands.items() if c.get("route", {}).get("method") == "GET" and not any(a["required"] for a in c["args"])}
        check("there are reads to check", len(reads) > 30, len(reads))
        boss = relay.owner()
        unread = {i: s for i, c in reads.items() for s in [boss.get(c["route"]["path"]).status_code] if s not in (200, 502)}  # 502: the device is not set up
        eq("every read answers", unread, {})
        # What changes something says where to read how things stand afterwards (#494), or answers with it itself.
        own_answer = ("obs.source", "obs.volume")
        changes = {i: c for i, c in commands.items() if c["risk"] != "blocked" and c.get("route", {}).get("method") != "GET" and i not in own_answer}
        eq("every change reads something back", [i for i, c in changes.items() if not c["read_back"]], [])
        unread = {p: s for p in {c["read_back"] for c in changes.values() if c["read_back"]} for s in [boss.get(p).status_code] if s not in (200, 502)}
        eq("every read-back answers", unread, {})
        eq("nobody signed out reads the list",relay.anonymous().get("/api/admin/commands").status_code, 401)
        # A command's permission is its route's own: each role is refused exactly the commands it is told it may not run.
        for role in ("viewer", "operator"):
            client = relay.user(role)
            mine = {c["id"]: c["allowed"] for c in client.get("/api/admin/commands").json()["commands"]}
            answers = {i: asked(client, c) for i, c in commands.items() if "route" in c and c["risk"] != "blocked"}
            check("there are route commands to check", len(answers) > 60, len(answers))
            eq(f"a {role} is refused what it may not run", {i: s for i, s in answers.items() if not mine[i] and s != 403}, {})
            # What the Owner is refused too is a setting's refusal (typed messages off, a macro not marked safe), not the role's.
            owner = relay.owner()
            stopped = {i: s for i, s in answers.items() if mine[i] and s in (401, 403, 405) and asked(owner, commands[i]) != s}
            eq(f"a {role} is let through to what it may", stopped, {})

with section("modules off"):
    with Live() as relay:
        commands = listed(relay)
        eq("no switched-off module's command is listed", sorted(i for i in commands if i.split(".")[0] in MODULES), [])

done()
