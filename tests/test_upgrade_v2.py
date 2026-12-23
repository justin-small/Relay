"""Upgrading from Relay 2.0: a docker-config folder as v2.0.0 wrote it, imported on the first-run page (#1027).

The settings, schedule, alert button, panel and recording below are what the v2.0.0 server saved when driven through its own
API.
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, tmpdir  # noqa: E402
from _live import PASSWORD, Live, skip_without_server  # noqa: E402

PANEL = "00112233445566778899aabbccddeeff"
RUN = "20261220-210506"
CONFIG = {
    "openai_api_key": "sk-test-v20-key", "admin_token": "test-admin-token", "audio_device": "ALSA: pulse", "input_channel": "mix",
    "source_language": "ENGLISH", "targets": {"SPANISH": {"enabled": True}, "PORTUGUESE": {"enabled": True}},
    "default_font_px": 56, "blocklist_file": "blocklist.txt", "recording": {"enabled": True, "dir": "recordings", "keep_runs": 20},
    "schedules": [{"id": "60b2a5ce", "name": "Saturday 9am", "enabled": True, "repeat": "weekly", "days": [6], "start_date": None,
                   "end_date": None, "start_time": "09:00", "stop_time": "10:30", "timezone": "America/Chicago"}],
    "panels": {PANEL: {"name": "Foyer panel", "feeds": [{"stream": "translation", "lang": "SPANISH"}], "feed_rev": 1,
                       "rotation_rev": 0}},
    "alerts": {"auto_stop_s": 90, "buttons": [{"id": "072e07a8", "name": "FOH booth", "icon": "bell", "panels": [PANEL],
                                               "screens": []}]},
    "host": "0.0.0.0", "admin_host": "127.0.0.1", "port": 8000, "admin_port": 8001,
    "realtime": {"translate_model": "gpt-realtime-translate", "transcribe_model": "gpt-live-transcribe", "translation_mode": "realtime"},
}


def old_install() -> Path:
    root = Path(tmpdir("relay-v20-"))
    state = root / "docker-config"
    (state / "recordings" / RUN).mkdir(parents=True)
    (state / "config.json").write_text(json.dumps(CONFIG), encoding="utf-8")
    (state / "blocklist.txt").write_text("forbiddenword\n", encoding="utf-8")
    meta = {"run_id": RUN, "started": 1797818706.6, "ended": 1797818707.6, "source_language": "ENGLISH", "targets": ["SPANISH"],
            "lines": 1}
    line = {"stream": "source", "lang": "ENGLISH", "seq": 1, "t0": 0.0, "t1": 1.0, "text": "Good morning church"}
    (state / "recordings" / RUN / "meta.json").write_text(json.dumps(meta), encoding="utf-8")
    (state / "recordings" / RUN / "lines.jsonl").write_text(json.dumps(line) + "\n", encoding="utf-8")
    return root


skip_without_server()
old = old_install()
with Live() as relay:
    client = relay.anonymous()
    section("import and first Owner")
    eq("import", client.post("/admin/import", data={"folder": str(old)}).status_code, 200)
    again = client.post("/admin/import", data={"folder": str(old)})
    eq("a second import is accepted", again.status_code, 200)
    check("and replaces nothing", "Imported: nothing new." in again.text)
    made = client.post("/admin/setup", data={"token": "test-admin-token", "username": "owner", "name": "Owner",
                                             "church": "First Church", "password": PASSWORD, "confirm": PASSWORD})
    eq("the old admin token makes the Owner", made.status_code, 303)

    section("what arrived")
    listing = client.get("/api/admin/schedules").json()
    schedule = listing["schedules"][0]
    eq("its time range is a window", [(w["days"], w["start_time"], w["stop_time"]) for w in schedule["windows"]], [([6], "09:00", "10:30")])
    eq("it still starts the captions", schedule["engine"], True)
    check("it has a next start", schedule["next_start"])
    eq("in the old zone", listing["timezone"], "America/Chicago")
    eq("the alert button", [b["name"] for b in client.get("/api/admin/alerts").json()["alerts"]["buttons"]], ["FOH booth"])
    eq("the panel's name", [p["name"] for p in client.get("/api/admin/panels").json()["panels"]], ["Foyer panel"])
    eq("the recording", [r["run_id"] for r in client.get("/api/admin/recordings").json()["runs"]], [RUN])
    buildings = client.get("/api/admin/buildings").json()
    eq("one building, named after the church", [b["name"] for b in buildings["buildings"]], ["First Church"])
    eq("and no building choices", buildings["several"], False)

done()
