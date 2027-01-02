"""The incident timeline (#1147) on a running server: what feeds it, who sees it, and where it goes."""
from __future__ import annotations

import io
import json
import sys
import threading
import time
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, wait_for  # noqa: E402
from _live import Live, skip_without_server  # noqa: E402

skip_without_server()

RUN = "20261220-100000"
BOARD = {"id": "booth", "name": "Booth", "ratio": "16/9", "cols": 12, "rows": 6, "public": True,
         "rotation": {"mode": "one"},
         "pages": [{"id": "p1", "name": "One", "items": [{"id": "t1", "type": "timeline", "x": 0, "y": 0, "w": 6, "h": 3,
                                                            "props": {"minutes": "30", "problems": False}, "style": {}}]}]}

with Live(config={"boards": [BOARD]}) as relay:
    owner = relay.owner()
    viewer = relay.user("viewer")
    operator = relay.user("operator")

    def entries(client=operator, query=""):
        return client.get("/api/admin/timeline" + query).json()["entries"]

    def said(text, client=operator, query=""):
        return wait_for(lambda: next((e for e in entries(client, query) if text in e["summary"]), None))

    section("who may see it")
    eq("a viewer may not", viewer.get("/api/admin/timeline").status_code, 403)
    eq("a viewer may not export it", viewer.get("/api/admin/timeline/export").status_code, 403)
    eq("signed out may not", relay.anonymous().get("/api/admin/timeline").status_code, 401)
    eq("an operator may", operator.get("/api/admin/timeline").status_code, 200)
    check("the page is in an operator's sidebar", 'data-page="timeline"' in operator.get("/admin").text)
    check("and not in a viewer's", 'data-page="timeline"' not in viewer.get("/admin").text)

    section("what feeds it")
    eq("a module is switched on", owner.post("/api/admin/modules/obs", json={"enabled": True}).status_code, 200)
    switched = said("Switched the OBS")
    check("the switch is there", switched is not None)
    eq("as a module entry, by who did it", (switched["kind"], switched["source"], switched["actor"]), ("module", "obs", "Owner"))
    check("no sign-in or account change is", not [e for e in entries() if e["source"] in ("auth", "user", "users", "account")])

    button = {"name": "Booth", "panels": [], "screens": ["Booth TV"]}
    eq("an alert button is made", owner.post("/api/admin/alerts", json={"auto_stop_s": 60, "buttons": [button]}).status_code, 200)
    made = owner.get("/api/admin/alerts").json()["alerts"]["buttons"][0]["id"]
    eq("and pressed", relay.viewer().post(f"/api/alerts/{made}/send", json={"from": "Drums"}).status_code, 200)
    alert = said("Booth", query="?kind=alert")
    check("the alert is there", alert is not None)

    section("a change is told in plain words (#1211)")
    eq("intercom is switched on", owner.post("/api/admin/modules/intercom", json={"enabled": True}).status_code, 200)
    channel = owner.post("/api/admin/intercom/channels", json={"name": "Stage crew"})
    eq("a channel is made", channel.status_code, 200)
    added = said("Added the intercom channel Stage crew")
    eq("and named, under its module", added and added["source"], "intercom")
    number = channel.json()["channel"]["id"] if "channel" in channel.json() else channel.json()["id"]
    eq("the channel is removed", owner.delete(f"/api/admin/intercom/channels/{number}").status_code, 200)
    check("which has no words of its own, so its module and what it is are named", said("Removed from Intercom: channels") is not None,
          [e["summary"] for e in entries()])
    eq("no entry shows a request", [e["summary"] for e in entries() if "/api/" in e["summary"]], [])

    section("a panel button press says how it went (#1271)")

    class Hook(BaseHTTPRequestHandler):
        def do_POST(self):
            self.rfile.read(int(self.headers["Content-Length"]))
            self.send_response(503 if self.path.startswith("/down?") else 204)
            self.end_headers()

        def log_message(self, *args):
            pass

    hook = ThreadingHTTPServer(("127.0.0.1", 0), Hook)
    threading.Thread(target=hook.serve_forever, daemon=True).start()
    at = f"http://127.0.0.1:{hook.server_port}"
    eq("panel buttons are switched on", owner.post("/api/admin/modules/button_surface", json={"enabled": True}).status_code, 200)
    buttons = [{"label": name, "type": "webhook", "url": f"{at}/{name}?token=hush"} for name in ("down", "up")]
    saved = owner.post("/api/admin/button-surface", json={"companion": "", "buttons": buttons})
    eq("two webhook buttons are saved", saved.status_code, 200)
    down, up = (b["id"] for b in saved.json()["buttons"])
    eq("the first fails", owner.post(f"/api/admin/button-surface/press/{down}").json()["ok"], False)
    eq("the second is accepted", owner.post(f"/api/admin/button-surface/press/{up}").json()["ok"], True)
    said("the request was accepted")
    presses = [e["summary"] for e in entries() if "panel button from" in e["summary"]]
    eq("newest first, and the failure is still told apart, with no address",
       presses, ["Pressed a panel button from the admin page: the request was accepted",
                 "Pressed a panel button from the admin page: it answered with an error"])
    hook.shutdown()

    section("filters and export")
    check("by kind", said("Switched the OBS", query="?kind=module&minutes=5") is not None)
    eq("another kind", entries(query="?kind=mic"), [])
    eq("only warnings and errors", sorted({e["level"] for e in entries(query="?problems=1")}), ["warning"])
    check("by module, person and text", said("Switched", query="?source=obs&actor=Owner&q=studio") is not None)
    csv = operator.get("/api/admin/timeline/export?kind=module")
    check("csv", csv.headers["content-type"].startswith("text/csv") and "Switched the OBS" in csv.text)
    as_json = operator.get("/api/admin/timeline/export?format=json").json()
    check("json", any("Switched the OBS" in e["summary"] for e in as_json["entries"]))

    section("the board widget")

    def rows(client):
        return client.get("/board/booth/_/data").json()["items"]["t1"]["rows"]

    check("an operator sees rows", any("Switched the OBS" in r["text"] for r in rows(operator)))
    check("a viewer is told to sign in", "Sign in" in rows(viewer)[0]["text"])
    check("so is anyone on the public port", "Sign in" in rows(relay.viewer())[0]["text"])

    section("the post-service pack")
    run = Path(relay.home, "recordings", RUN)
    run.mkdir(parents=True)
    now = time.time()
    meta = {"run_id": RUN, "started": now - 60, "ended": now + 60, "source_language": "ENGLISH", "targets": []}
    (run / "meta.json").write_text(json.dumps(meta), encoding="utf-8")

    def names(query):
        got = owner.get(f"/api/admin/recordings/{RUN}/export.zip{query}")
        eq(f"the zip {query}", got.status_code, 200)
        return zipfile.ZipFile(io.BytesIO(got.content))

    check("left out unless asked", f"{RUN}/timeline.csv" not in names("").namelist())
    check("put in when asked", "Switched the OBS" in names("?timeline=1").read(f"{RUN}/timeline.csv").decode())

done()
