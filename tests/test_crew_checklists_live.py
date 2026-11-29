"""Crew checklists (#232) over HTTP against the running servers (#663): who may write a list, team leads, what a person sees
and ticking, with no Planning Center plan behind it.

The black-box half of tests/test_crew_checklists.py (the Rust Crew module, `RELAY_RUST_CREW`, #683). The parts that need a
followed plan (the positions a person fills, a new plan starting fresh, the board's progress per plan) feed fake plan data
into the app's process, so they stay there, and in native/modules/crew/tests, until the app is removed (#665).

Run: .venv/bin/python tests/test_crew_checklists_live.py
"""
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

with Live(config={"modules": {"crew": {"enabled": True}}}, env={"RELAY_RUST_CREW": "1"}) as relay:
    owner = relay.owner()
    booth = relay.user("operator", "booth")
    mike_c, lead_c = relay.user("member", "mike"), relay.user("member", "lena")
    ids = {u["username"]: u["id"] for u in owner.get("/api/admin/users").json()["users"]}
    lena = ids["lena"]

    with section("writing templates"):
        good = {"title": "Camera setup", "position": "camera", "items": ["Power on", "White balance", " ", "Check tally"]}
        eq("a member who leads nothing may not", mike_c.post("/crew/api/checklists/templates", json=good).status_code, 403)
        eq("a member may not even list them", mike_c.get("/crew/api/checklists/templates").status_code, 403)
        r = booth.post("/crew/api/checklists/templates", json=good)
        eq("an operator adds one (blank items dropped)", (r.status_code, [i["text"] for i in r.json()["templates"][0]["items"]]),
           (200, ["Power on", "White balance", "Check tally"]))
        cam = r.json()["templates"][0]["id"]
        r = booth.post("/crew/api/checklists/templates", json={"title": "Everyone", "position": "", "items": ["Phone silent"]})
        eq("an operator adds one for everyone", r.status_code, 200)
        for label, bad in (("no title", {**good, "title": " "}), ("no items", {**good, "items": []}), ("items not a list", {**good, "items": "x"}),
                           ("a long item", {**good, "items": ["x" * 141]}), ("too many", {**good, "items": ["a"] * 41}),
                           ("not text", {**good, "title": 5})):
            eq(f"refused: {label}", booth.post("/crew/api/checklists/templates", json=bad).status_code, 400)

    with section("team leads"):
        eq("an operator names a lead", booth.post("/api/admin/crew/checklist-leads", json={"user_id": lena, "position": "Audio"}).status_code, 200)
        eq("a member may not name one", mike_c.post("/api/admin/crew/checklist-leads", json={"user_id": ids["mike"], "position": "Camera"}).status_code, 403)
        eq("no such person", booth.post("/api/admin/crew/checklist-leads", json={"user_id": 9999, "position": "Audio"}).status_code, 404)
        r = lead_c.get("/crew/api/checklists/templates")
        eq("a lead sees only their position's lists (none yet)", (r.status_code, r.json()["templates"], r.json()["all"]), (200, [], False))
        r = lead_c.post("/crew/api/checklists/templates", json={"title": "Audio setup", "position": "AUDIO", "items": ["Mute mics", "Soundcheck"]})
        eq("a lead writes for their position", r.status_code, 200)
        audio = r.json()["templates"][0]["id"]
        eq("not for another", lead_c.post("/crew/api/checklists/templates", json=good).status_code, 403)
        eq("not for everyone", lead_c.post("/crew/api/checklists/templates", json={"title": "x", "position": "", "items": ["a"]}).status_code, 403)
        eq("not to change another's", lead_c.put(f"/crew/api/checklists/templates/{cam}", json=good).status_code, 403)
        eq("not to move their own onto another", lead_c.put(f"/crew/api/checklists/templates/{audio}", json={**good, "title": "Audio setup"}).status_code, 403)
        eq("not to delete another's", lead_c.delete(f"/crew/api/checklists/templates/{cam}").status_code, 403)
        eq("a missing list is 404", lead_c.put("/crew/api/checklists/templates/9999", json=good).status_code, 404)
        eq("a lead sees their own list only", [t["title"] for t in lead_c.get("/crew/api/checklists/templates").json()["templates"]], ["Audio setup"])
        eq("an operator sees all", len(booth.get("/crew/api/checklists/templates").json()["templates"]), 3)

    with section("what a person sees, with no plan"):
        r = mike_c.get("/crew/api/checklists").json()
        eq("a person not matched to Planning Center gets only the everyone list", [l["title"] for l in r["lists"]], ["Everyone"])
        eq("Mike is not an editor", r["editor"], False)
        eq("Lena, the lead, is", lead_c.get("/crew/api/checklists").json()["editor"], True)
        item = r["lists"][0]["items"][0]["id"]
        eq("done must be a bool", mike_c.put(f"/crew/api/checklists/item/{item}", json={"done": "yes"}).status_code, 400)
        eq("a member may not read the board", mike_c.get("/api/admin/crew/checklists").status_code, 403)
        eq("an operator reads it", booth.get("/api/admin/crew/checklists").status_code, 200)

    with section("removing"):
        eq("a lead deletes their own", lead_c.delete(f"/crew/api/checklists/templates/{audio}").status_code, 200)
        eq("an operator deletes one", booth.delete(f"/crew/api/checklists/templates/{cam}").status_code, 200)
        r = booth.delete(f"/api/admin/crew/checklist-leads/{lena}?position=Audio")
        eq("a lead is removed", (r.status_code, r.json()["leads"]), (200, []))
        eq("and may no longer edit", lead_c.post("/crew/api/checklists/templates", json={"title": "x", "position": "Audio", "items": ["a"]}).status_code, 403)

done()
