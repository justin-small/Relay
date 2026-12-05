"""Every route the Rust server has ported answers as the Python server does (#663).

Two servers with the same config and the same accounts: the Rust server alone (so only what it has ported answers) and the
Python app by itself. Each route of the Python app that the Rust server also serves is called on both, signed out, as a
Viewer and as the Owner, and the two answers are compared. A route ported later is checked with no line added here.

* signed out, any method: the same status and sentence;
* as a Viewer, any method: refused by one means refused by the other;
* as the Owner, every GET that ends: the same status, and JSON with the same keys and types.

A difference that is meant is listed in KNOWN with its reason; a listed one that no longer differs fails too, so the list
only shrinks. Goes with the Python server (#665).

Run: .venv/bin/python tests/test_parity_live.py
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, tmpdir  # noqa: E402
from _live import ROOT, Live, PythonOnly, skip_without_server  # noqa: E402

skip_without_server()

LIST = """
import json
from fastapi.routing import APIRoute
from app.main import app
from app.modules import modules

def walk(routes):
    for r in routes:
        if isinstance(r, APIRoute):
            yield r
        elif hasattr(r, "original_router"):
            yield from walk(r.original_router.routes)

routes = {(m, r.path) for r in walk(app.routes) for m in r.methods - {"HEAD", "OPTIONS"}}
for module in modules.all():
    for router in module.routers():
        routes |= {(m, r.path) for r in walk(router.routes) for m in r.methods - {"HEAD", "OPTIONS"}}
print(json.dumps({"modules": [m.manifest.id for m in modules.all()], "routes": sorted(routes)}))
"""

# Answers that never end (event streams, sound and pictures) have no body to compare.
ENDLESS = re.compile(r"stream|/events|/pull|/listen|/level|/live$")
# The gates the Rust server puts behind a flag until the whole of that part is ported.
FLAGS = {f"RELAY_RUST_{x}": "1" for x in ("SHOW", "CREW", "INTERCOM", "AUDIO", "CAPTIONS", "PHONES")}
# What only a running listener knows: the Python app alone opens none.
RUNTIME = {".port.bound"}

# "METHOD path" -> why Rust and Python differ there on purpose, or the issue that will end it.
KNOWN_UNSERVED = {
    "POST /api/admin/modules/{mid}/test": "Rust mounts one test route for each module that has a test, not one with the id in it",
}
KNOWN = {
    "OWNER /api/targets": "captions health is the app's module, and NDI is a stub in the app and a module the Rust server "
                          "starts only where the NDI runtime is installed",
    "OWNER /crew/api/chat/history": "asked with no channel, both answer 422; Rust gives a sentence where FastAPI lists the field",
}


def python_routes():
    home = tmpdir("relay-routes-")
    env = {**os.environ, "RELAY_HOME": home, "RELAY_CONFIG": os.path.join(home, "config.json"), "RELAY_KEY_STORE": "file"}
    out = subprocess.run([sys.executable, "-c", LIST], cwd=ROOT, env=env, capture_output=True, text=True,
                         timeout=120)  # allow-timeout: imports the whole app
    if out.returncode:
        raise RuntimeError(out.stderr[-3000:])
    info = json.loads(out.stdout.splitlines()[-1])
    return info["modules"], [tuple(r) for r in info["routes"]]


def concrete(path: str) -> str:
    return re.sub(r"\{[^}]+\}", "1", path)


def call(client, method: str, path: str):
    reply = client.request(method, concrete(path), json={} if method != "GET" else None)
    try:
        return reply.status_code, reply.json()
    except ValueError:
        return reply.status_code, None


def differences(py, rust, at: str = "") -> list[str]:
    """Keys one side lacks and values of another type. Numbers are one type (24 and 24.0 are the same to a page), and
    lists are compared only as lists: what is in them depends on the machine and the moment."""
    if isinstance(py, dict) and isinstance(rust, dict):
        found = []
        for key in sorted(set(py) | set(rust)):
            here = f"{at}.{key}"
            if key not in py:
                found.append("only Rust has " + here)
            elif key not in rust:
                found.append("only Python has " + here)
            else:
                found += differences(py[key], rust[key], here)
        return found
    number = (int, float)
    if isinstance(py, number) and isinstance(rust, number) and not isinstance(py, bool) and not isinstance(rust, bool):
        return []
    if type(py) is not type(rust) and at not in RUNTIME:
        return [f"{at}: Python {type(py).__name__}, Rust {type(rust).__name__}"]
    return []


modules, routes = python_routes()
# Settings no Viewer may read back from /api/admin/state. Made at run time: they are not anyone's.
HIDDEN = {k: f"{k}-{os.getpid()}-hidden" for k in ("app_id", "secret")}
CONFIG = {"modules": {i: {"enabled": True} for i in modules},
          "planning_center": dict(HIDDEN),
          # Hundreds of requests from one address: the limits are for a hostile client.
          "security": {"rate": {"default": [100000, 60], "login": [1000, 60]}}}
found: dict[str, str] = {}      # "WHO path" or "METHOD path" -> what differed

with Live(config=CONFIG, env=FLAGS, app=False) as rust, PythonOnly(config=CONFIG) as python:
    # The accounts first: the signed-out walk below posts to the sign-in forms, which counts as failed sign-ins.
    viewer_r, viewer_p = rust.user("viewer"), python.user("viewer")
    owner_r, owner_p = rust.owner(), python.owner()

    # Before the walks below, one of which signs the Viewer out.
    with section("saved secrets stay on the server"):
        for who, client in (("Python", viewer_p), ("Rust", viewer_r)):
            shown = client.get("/api/admin/state").text
            check(f"{who} sends a Viewer neither the Planning Center app ID nor its secret",
                  "planning_center" in shown and not any(v in shown for v in HIDDEN.values()) and "enc:v1:" not in shown, shown[:400])

    with section("which of the Python server's routes the Rust server serves"):
        anon_r, anon_p = rust.anonymous(), python.anonymous()
        served, unserved = [], []
        for method, path in routes:
            if ENDLESS.search(path):
                continue
            mine = call(anon_r, method, path)
            # A path the server does not have is 404 (or 405 where it has the path and not the method).
            theirs = call(anon_p, method, path)
            if mine[0] in (404, 405) and theirs[0] not in (404, 405):
                unserved.append(f"{method} {path}")
            elif mine[0] not in (404, 405):
                served.append((method, path, theirs, mine))
        print(f"  {len(served)} served by Rust, {len(unserved)} not")
        for r in unserved:
            print("    not served:", r)
        check("the walk found the ported routes", len(served) >= 350, len(served))
        # A route of the operator's API that the page calls must be there once its module is ported.
        missing = [r for r in unserved if r.split(" ", 1)[1].startswith("/api/admin") and r not in KNOWN_UNSERVED]
        eq("every operator route is served, or is listed as not", missing, [])
        eq("nothing listed as not served is served now", sorted(set(KNOWN_UNSERVED) - set(unserved)), [])

    with section("signed out"):
        for method, path, theirs, mine in served:
            if theirs[0] != mine[0] or (theirs[0] in (401, 403) and theirs[1] != mine[1]):
                found[f"ANON {method} {path}"] = f"Python {theirs}, Rust {mine}"

    with section("as a Viewer"):
        for method, path, *_ in served:
            theirs, mine = call(viewer_p, method, path), call(viewer_r, method, path)
            if (theirs[0] in (401, 403)) != (mine[0] in (401, 403)):
                found[f"VIEWER {method} {path}"] = f"Python {theirs[0]}, Rust {mine[0]}"

    with section("as the Owner, every GET"):
        for method, path, *_ in served:
            if method != "GET" or path.startswith("/admin"):
                continue
            theirs, mine = call(owner_p, method, path), call(owner_r, method, path)
            if theirs[0] != mine[0]:
                found[f"OWNER {path}"] = f"Python {theirs[0]} {str(theirs[1])[:200]}, Rust {mine[0]} {str(mine[1])[:200]}"
            elif differences(theirs[1], mine[1]):
                found[f"OWNER {path}"] = "; ".join(differences(theirs[1], mine[1]))

with section("the answers match"):
    for where, what in sorted(found.items()):
        if where not in KNOWN:
            check(where, False)
            print("\n".join("    " + w for w in what.split("; ")))
    eq("no difference beyond the listed ones", sorted(set(found) - set(KNOWN)), [])
    eq("nothing listed as different matches now", sorted(set(KNOWN) - set(found)), [])

done()
