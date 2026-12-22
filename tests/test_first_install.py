"""What a new install gets: the example settings, the open-file limit, the pairing address and the viewer port's 404."""
from __future__ import annotations

import json
import os
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, section  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent

section("config.example.json")
example = json.loads((ROOT / "config.example.json").read_text(encoding="utf-8"))
# A copied example must leave the addresses and ports at their defaults: the panel is opened from another computer.
check("names no address or port of the server", not {"host", "admin_host", "port", "admin_port"} & set(example))

skip_without_server()

lowered = False
if os.name != "nt":
    import resource

    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    if hard == resource.RLIM_INFINITY or hard > 1024:
        resource.setrlimit(resource.RLIMIT_NOFILE, (512, hard))  # the server inherits it
        lowered = True

with Live(config={"admin_host": "0.0.0.0"}) as relay:
    if lowered:
        resource.setrlimit(resource.RLIMIT_NOFILE, (soft, hard))
    section("Open files")
    if lowered:
        log = re.sub(r"\x1b\[[0-9;]*m", "", relay.log.read_text(encoding="utf-8", errors="replace"))
        line = next((x for x in log.splitlines() if "open-file limit" in x), "")
        check("the server raises a low limit: " + line, "open-file limit" in line and "open_files=512" not in line)

    section("A panel address typed on the viewer port")
    page = relay.viewer().get("/admin", headers={"Accept": "text/html"})
    check("gets a page to read, not JSON", page.status_code == 404 and page.headers["content-type"].startswith("text/html"))

    section("The pairing command's address")
    made = relay.owner().post("/api/admin/helpers/code")
    check("a code is made", made.status_code == 200)
    address = made.json().get("address", "")
    # A machine with no network has no address another computer could use.
    check("never this computer's own: " + address, not address.startswith(("127.", "localhost")))

done()
