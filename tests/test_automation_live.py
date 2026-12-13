"""Automation rules (#933) over HTTP: who may read and change them, what is saved, and the dry-run preview."""
import json

from _harness import check, done, eq, section, wait_for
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

    with section("a rule runs a command through its own route"):
        # A raised alert runs `captions.history_lines` (#324), which posts to /api/admin/config as the Automation user.
        owner.post(f"{API}/rehearsal", json={"on": False})
        panel = f"{1:032x}"
        relay.viewer().post("/api/panels/checkin", json={"id": panel, "name": "Booth", "version": "0.5.0",
                                                         "scripts": ["latin"], "feeds": [{"stream": "alert"}]})
        saved = owner.post("/api/admin/alerts", json={"buttons": [{"name": "A", "panels": [panel]}]})
        check("the button is saved", saved.status_code == 200, saved.text)
        button = saved.json()["alerts"]["buttons"][0]["id"]
        owner.put(f"{API}/rules", json={"rules": [{"name": "Fewer lines", "enabled": True,
                                                   "trigger": {"kind": "alert.raised", "value": ""},
                                                   "actions": [{"action": "captions.history_lines", "value": "7"}]}]})
        eq("the alert is raised", owner.post(f"/api/alerts/{button}/send", json={}).status_code, 200)
        lines = lambda: json.loads(relay.config_path.read_text(encoding="utf-8")).get("history_lines")
        wait_for(lambda: lines() == 7)
        eq("the setting changed", lines(), 7)

done()
