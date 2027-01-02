"""Parent paging from end to end against relay-mock (docs/mock-server.md): the mock's Check-Ins rooms are listed, a room's page and a paired
panel show only that room's children, a page puts the child's code in the fake ProPresenter, and check-ins added and checked out in the mock show up.

Run: .venv/bin/python tests/test_parent_paging_mock_live.py
"""
from __future__ import annotations

import hashlib
import json
import shutil
import ssl
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, skip, wait_for  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402
from _mock import Mock  # noqa: E402

skip_without_server()
if shutil.which("cargo") is None:
    skip("cargo is not installed")

A = "/api/admin/parent-paging"

with section("parent paging against relay-mock"):
    with Mock() as mock:
        config = mock.config()
        config["modules"]["parent_paging"] = {"enabled": True}
        config["parent_paging"] = {"mode": "queue", "message": "MSG1", "token": "room"}
        with Live(config=config, env=mock.env) as relay:
            admin = relay.owner()
            rooms = {r["name"]: r for r in admin.get(A + "/locations").json()["locations"]}
            eq("the mock's rooms are listed", sorted(rooms), ["Nursery", "Preschool"])

            def add(name: str) -> tuple[str, str]:
                r = admin.post(A + "/rooms", json={"location_id": rooms[name]["id"], "name": name, "event": rooms[name]["event"]})
                rid = r.json()["room"]["id"]
                return rid, admin.get(A + f"/rooms/{rid}/link").json()["path"]

            nursery, nursery_page = add("Nursery")
            _, preschool_page = add("Preschool")

            kids = admin.get(nursery_page + "/state").json()["kids"]
            eq("the room lists its own children, not volunteers or another room's", [k["name"] for k in kids], ["Ada M."])
            code = kids[0]["code"]

            def told() -> str:
                return json.dumps(mock.devices()["propresenter"]["state"]["messages"])

            eq("a child is paged", admin.post(nursery_page + "/page", json={"kid": kids[0]["id"]}).status_code, 200)
            page = admin.get(A).json()["pages"][0]["id"]
            eq("the operator shows it", admin.post(A + f"/pages/{page}/show").status_code, 200)
            check("the code reaches ProPresenter", wait_for(lambda: f"{code}" in told(), timeout=5), told())
            check("and never the child's name", "Ada" not in told(), told())

            # Preschool has not been read yet, so nothing is cached for it.
            mock.act("planning_center", "check_in", "Cal Mock, Preschool")
            mock.act("planning_center", "check_out", "Ben Mock")
            eq("a check-in and a check-out in Planning Center show", [k["name"] for k in admin.get(preschool_page + "/state").json()["kids"]], ["Cal M."])

            # A panel: it checks in on the viewer port, then is paired to the room with the code made from its key and Relay's certificate.
            pid, key = "0123456789abcdef" * 2, "b" * 32
            relay.viewer().post("/api/panels/checkin", json={"id": pid, "name": "Nursery", "version": "0.8.0", "feeds": [{"stream": "paging"}]})
            panel, ask = relay.anonymous(), {"panel": pid, "key": key}
            panel.post("/paging/_panel/state", json=ask)
            der = ssl.PEM_cert_to_DER_cert(Path(relay.home, "certs", "admin.crt").read_text())
            digits = hashlib.sha256(f"{hashlib.sha256(der).hexdigest()}:{key}".encode()).hexdigest()[:16].upper()
            pair_code = " ".join(digits[i:i + 4] for i in range(0, 16, 4))
            eq("the panel is paired to the room", admin.post(A + f"/panels/{pid}/pair", json={"room": nursery, "code": pair_code}).status_code, 200)
            got = panel.post("/paging/_panel/state", json=ask).json()
            eq("and shows only that room's child and code", (got["room"], [(k["name"], k["code"]) for k in got["kids"]]), ("Nursery", [("Ada M.", code)]))

done()
