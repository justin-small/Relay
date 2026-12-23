"""The command list (#324) of the running server: every command says what it does, who may run it and how risky it is, its route is
there and refuses a viewer, and a switched-off module's commands are not listed.

`tests/commands_list.txt` is the list with every module on: each command, its permission and its route. A command added, removed or
moved fails here until the file is recorded again and its diff read:

    .venv/bin/python tests/test_commands.py --record
"""

import re
import sys
from pathlib import Path

from _harness import check, done, eq, section
from _live import Live, skip_without_server

skip_without_server()

COMMITTED = Path(__file__).resolve().parent / "commands_list.txt"


def listed(relay):
    reply = relay.owner().get("/api/admin/commands")
    eq("the list is served", reply.status_code, 200)
    return {c["id"]: c for c in reply.json()["commands"]}


def line(command):
    route = command.get("route")
    return " ".join([command["id"], command["permission"] or "-", *([route["method"], route["path"]] if route else ["-"])])


def filled(path):
    return re.sub(r"\{[^}]+\}", "1", path)


def sample(arg):
    return {"integer": arg.get("min", 1), "number": 0, "boolean": True, "list": []}.get(
        arg["type"], (arg.get("allowed") or ["x"])[0]
    )


def asked(client, command):
    """What the command's route answers to `client`, sent every argument the command has."""
    body = {a["name"]: sample(a) for a in command["args"] if "{" + a["name"] + "}" not in command["route"]["path"]}
    return client.request(command["route"]["method"], filled(command["route"]["path"]), json=body).status_code


def has_route(client, method, path):
    """OPTIONS, which no route takes, names in `Allow` the methods the path has; a path that is no route names none."""
    allow = client.request("OPTIONS", filled(path)).headers.get("allow", "")
    return method in [m.strip() for m in allow.split(",")]


with Live() as relay:
    boss = relay.owner()
    modules = [m["id"] for m in boss.get("/api/admin/modules").json()["modules"]]
    of_a_module = lambda commands: sorted(i for i in commands if i.split(".")[0] in modules)  # noqa: E731

    with section("modules off"):
        check("the server names its modules", len(modules) > 30, modules)
        eq("no switched-off module's command is listed", of_a_module(listed(relay)), [])

    with section("every module on"):
        eq("each is switched on", [m for m in modules if boss.post(f"/api/admin/modules/{m}", json={"enabled": True}).status_code != 200], [])
        commands = listed(relay)
        got = sorted(line(c) for c in commands.values())
        if "--record" in sys.argv:
            COMMITTED.write_text("\n".join(got) + "\n", encoding="utf-8")
        want = COMMITTED.read_text(encoding="utf-8").splitlines()
        eq("no command is gone, or has lost or changed its permission or route", sorted(set(want) - set(got)), [])
        eq("and none is there that the committed list does not have", sorted(set(got) - set(want)), [])
        permissions = set(boss.get("/api/admin/me").json()["permissions"])
        eq("every permission named is one there is", sorted({c["permission"] for c in commands.values() if c["permission"]} - permissions), [])
        with_route = {i: c for i, c in commands.items() if "route" in c}
        check("there are routes to check", len(with_route) > 150, len(with_route))
        eq("a path that is no route is told apart", has_route(boss, "GET", "/api/admin/nothing-of-the-kind"), False)
        eq("every command's route is there, by its method",
           sorted(i for i, c in with_route.items() if not has_route(boss, c["route"]["method"], c["route"]["path"])), [])
        eq("every command has a description", [i for i, c in commands.items() if not c["description"].strip()], [])
        eq("every command has a risk", [i for i, c in commands.items() if c["risk"] not in ("safe", "confirm", "blocked")], [])
        # The owner holds every permission there is, so a command the owner may not run names none of them.
        eq("every command has a real permission", [i for i, c in commands.items() if c["risk"] != "blocked" and not c["allowed"]], [])
        bad = [i for i, c in commands.items() for a in c["args"] if not a["description"].strip() or not a["type"]]
        eq("every argument is described and typed", bad, [])
        # A read (a GET with nothing to fill in) is a route that answers: not one that is missing or wants another method.
        reads = {i: c for i, c in commands.items() if c.get("route", {}).get("method") == "GET" and not any(a["required"] for a in c["args"])}
        check("there are reads to check", len(reads) > 30, len(reads))
        unread = {i: s for i, c in reads.items() for s in [boss.get(c["route"]["path"]).status_code] if s not in (200, 502)}  # 502: the device is not set up
        eq("every read answers", unread, {})
        # What changes something says where to read how things stand afterwards (#494), or answers with it itself.
        own_answer = ("obs.source", "obs.volume")
        changes = {i: c for i, c in commands.items() if c["risk"] != "blocked" and c.get("route", {}).get("method") != "GET" and i not in own_answer}
        eq("every change reads something back", [i for i, c in changes.items() if not c["read_back"]], [])
        unread = {p: s for p in {c["read_back"] for c in changes.values() if c["read_back"]} for s in [boss.get(p).status_code] if s not in (200, 502)}
        eq("every read-back answers", unread, {})
        eq("nobody signed out reads the list", relay.anonymous().get("/api/admin/commands").status_code, 401)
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

done()
