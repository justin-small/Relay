"""Automation rules (#933) over HTTP: who may read and change them, what is saved, and the dry-run preview."""
from _harness import check, done, eq, section
from _live import Live

API = "/api/admin/automation"

with Live() as relay:
    owner = relay.owner()
    viewer = relay.user("viewer")
    operator = relay.user("operator")
    rule = {"name": "Walk-in", "enabled": True, "trigger": {"kind": "captions.started", "value": ""},
            "actions": [{"action": "captions.stop", "value": ""}]}

    with section("who may"):
        eq("signed out is refused", relay.anonymous().get(API).status_code, 401)
        eq("a viewer may read", viewer.get(API).status_code, 200)
        eq("an operator may not save", operator.put(f"{API}/rules", json={"rules": [rule]}).status_code, 403)
        eq("…or switch rehearsal", operator.post(f"{API}/rehearsal", json={"on": True}).status_code, 403)

    with section("what is offered"):
        view = owner.get(API).json()
        check("core's triggers", {"captions.started", "schedule.opened", "alert.raised"} <= {t["kind"] for t in view["triggers"]},
              view["triggers"])
        check("core's actions", {"captions.stop", "alerts.message"} <= {a["id"] for a in view["actions"]}, view["actions"])

    with section("saving"):
        r = owner.put(f"{API}/rules", json={"rules": [rule, {**rule, "name": "Second"}]})
        eq("saved", r.status_code, 200)
        first, second = r.json()["rules"]
        check("each has its own id", first["id"] and first["id"] != second["id"])
        owner.put(f"{API}/rules", json={"rules": [second, first]})
        eq("the order is kept", [x["name"] for x in owner.get(API).json()["rules"]], ["Second", "Walk-in"])
        eq("a rule with no name is refused", owner.put(f"{API}/rules", json={"rules": [{**rule, "name": ""}]}).status_code, 400)
        eq("an action nobody offers is refused",
           owner.put(f"{API}/rules", json={"rules": [{**rule, "actions": [{"action": "nope.nope"}]}]}).status_code, 403)
        eq("something that is not a list is refused", owner.put(f"{API}/rules", json={"rules": 1}).status_code, 422)

    with section("rehearsal and preview"):
        eq("on", owner.post(f"{API}/rehearsal", json={"on": True}).json()["rehearsal"], True)
        r = viewer.post(f"{API}/rules/{first['id']}/preview")
        check("a preview says what would run", r.json()["detail"].startswith("Would: "), r.text)
        eq("an unknown rule", viewer.post(f"{API}/rules/nope/preview").status_code, 404)

done()
