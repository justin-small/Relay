"""The pages in a real browser (Playwright, headless Chromium), used as real people would: the viewer pages with
no account, then one person of each role (Member, Viewer, Operator, Admin, Owner) signing in through the sign-in
form. For each role the operator panel shows exactly the pages that role's permissions allow (as the server's
/api/admin/me lists them), the Start button only where it may start captions, and every page the role
can open runs with no script error, no console error and no failed request -- a 403 there means the page asked
for something its user may not have. A Member is sent home instead of into the panel.
This is the only test that runs the templates and app/static/ JavaScript together.

Skipped when Playwright is not installed. To run it:

    pip install playwright==1.65.2 && python -m playwright install chromium-headless-shell
    python tests/test_browser.py
"""
import contextlib
import json
import os
import socketserver
import sys
import threading
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from _harness import check, done, eq, no_display, section, skip, wait_for  # noqa: E402
from _live import PASSWORD, Live, skip_without_server  # noqa: E402
from _style_probe import EXEMPT, PROBE  # noqa: E402


def unavailable(reason):
    """A developer without a browser skips; where RELAY_REQUIRE_TOOLS names chromium (CI), that is a failure."""
    if "chromium" in os.environ.get("RELAY_REQUIRE_TOOLS", "").split(","):
        check(f"a browser is required here: {reason}", False)
        done()
    skip(reason)


try:
    from playwright.sync_api import Error as PlaywrightError, sync_playwright
except ImportError:
    unavailable("Playwright is not installed (pip install playwright, then python -m playwright install "
                "chromium-headless-shell)")

skip_without_server()
MODULES = sorted(p.name for p in (Path(__file__).resolve().parent.parent / "native" / "modules").iterdir()
                 if (p / "Cargo.toml").exists())

# This test loads the panel far faster than any person, so a fast machine used to run into the request limits (429) and fail
# somewhere at random. Five to ten times the defaults leaves room for that and still stops a page that asks without end.
# The limits themselves are tested in test_rust_hardening.py.
ROOMY = {"rate": {"default": [6000, 60], "operator": [24000, 60], "login": [100, 60]}}
relay = Live(config={"security": ROOMY,
                     "modules": {"ndi": {"enabled": True}, "intercom": {"enabled": True}, "remote_access": {"enabled": True},
                                 "intercom_remote": {"enabled": True}, "talkback": {"enabled": True}}})
relay.start()
ROLES = ["member", "viewer", "operator", "admin", "owner"]
# One person of each role, named after it, and what the server says each may do.
PERMISSIONS = {role: relay.user(role).get("/api/admin/me").json()["permissions"] for role in ROLES}
BASE = relay.admin_url              # the operator panel
VIEWER = relay.viewer_url


@contextlib.contextmanager
def videohub():
    """A two by two Videohub on a port of its own: it sends its status to whoever connects, and listens."""
    prelude = ("PROTOCOL PREAMBLE:\nVersion: 2.8\n\n"
               "VIDEOHUB DEVICE:\nDevice present: true\nModel name: Blackmagic Smart Videohub\nVideo inputs: 2\nVideo outputs: 2\n\n"
               "INPUT LABELS:\n0 Camera 1\n1 Camera 2\n\nOUTPUT LABELS:\n0 Main\n1 Overflow\n\n"
               "VIDEO OUTPUT LOCKS:\n0 U\n1 U\n\nVIDEO OUTPUT ROUTING:\n0 0\n1 1\n\nEND PRELUDE:\n\n").encode()

    class Hub(socketserver.BaseRequestHandler):
        def handle(self):
            self.request.sendall(prelude)
            while said := self.request.recv(4096):
                self.request.sendall(b"ACK\n\n" * said.count(b"\n\n"))

    with socketserver.ThreadingTCPServer(("127.0.0.1", 0), Hub) as server:
        server.daemon_threads = True
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            yield server.server_address[1]
        finally:
            server.shutdown()


def browser_context(browser, **kwargs):
    # The panel's certificate is its own, minted for this folder; this test talks to a server it started itself.
    return browser.new_context(ignore_https_errors=True, **kwargs)

# Viewer pages anyone may open.
PUBLIC = ["/", "/transcription", "/translation", "/both", "/present", "/status"]
# The operator panel's own pages (data-page in app/templates/admin.html) and the permission each needs.
# Module pages come and go with their modules and are not listed.
NAV = {"health": "session.view", "audio": "audio.manage", "targets": "targets.manage", "panels": "panels.view",
       "alerts": "alerts.view", "urls": "session.view", "overlay": "overlays.view", "recordings": "recordings.view",
       "schedules": "schedules.view", "blocklist": "blocklist.manage", "credentials": "credentials.manage",
       "appearance": "settings.manage", "aimodels": "settings.manage", "users": "users.view", "audit": "audit.view", "modules": "modules.view",
       "racks": "network.view", "network": "network.view", "spare": "spare.manage"}
# Long-lived streams are cut when a page is closed; that is not a failure.
STREAMS = ("/stream", "/events", "/live/stream", "/ws")


def watch(page):
    seen = {"errors": [], "console": [], "failed": []}
    page.on("pageerror", lambda e: seen["errors"].append(str(e)))
    page.on("console", lambda m: seen["console"].append(m.text) if m.type == "error" else None)
    page.on("requestfailed", lambda r: None if any(s in r.url for s in STREAMS)
            else seen["failed"].append(f"{r.url} ({r.failure})"))
    page.on("response", lambda r: seen["failed"].append(f"{r.url} {r.status}")
            if r.status >= 400 and not r.url.endswith("/favicon.ico") else None)
    return seen



TAB_TITLE = ("n => JSON.parse(document.querySelector(`#nav a[data-pages~='${n}']`).dataset.tabs)"
             ".find(t => t[0] === n)[1]")


def nav_click(page, name):
    """Use the operator directory, including pages that also have a tab bar."""
    target = page.locator(f"#nav .directory a[data-destination='{name}']:visible")
    if not target.count():
        back = page.locator("#nav .directory-group:not([hidden]) > button")
        if back.count():
            back.click()
    if not target.count():
        group = page.locator(f"#nav .directory-group:has(a[data-destination='{name}']) .grp").inner_text()
        page.get_by_role("button", name=group, exact=True).first.click()
    target.click()
    page.locator(f"#page-{name}").wait_for(state="visible")


def visit(context, path, base=None):
    page = context.new_page()
    seen = watch(page)
    r = page.goto((base or BASE) + path, wait_until="load")
    page.wait_for_timeout(500)              # let the page's scripts run their first fetches
    return page, r, seen


def clean(path, r, seen):
    eq(f"{path}: loads", r.status if r else None, 200)
    eq(f"{path}: no script error", seen["errors"], [])
    eq(f"{path}: no console error", seen["console"], [])
    eq(f"{path}: no failed request", seen["failed"], [])


try:
    with sync_playwright() as pw:
        try:
            browser = pw.chromium.launch(env=no_display())
        except PlaywrightError as e:
            relay.stop()
            unavailable(f"Playwright's Chromium is not installed ({str(e).splitlines()[0]})")
        context = browser_context(browser)

        with section("viewer pages"):
            for path in PUBLIC:
                page, r, seen = visit(context, path, VIEWER)
                clean(path, r, seen)
                page.close()

        with section("viewer pages at phone width"):
            pctx = browser_context(browser, viewport={"width": 375, "height": 812})
            for path in PUBLIC:
                if path.startswith("/overlay"):
                    continue
                page, r, seen = visit(pctx, path, VIEWER)
                if page.locator("[data-font=up]").count():
                    check(f"{path}: A+ and A- stay on a 375px screen", page.evaluate(
                        "() => ['up', 'down'].every(k => { const b = document.querySelector('[data-font=' + k + ']'); "
                        "const r = b.getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth; })"))
                check(f"{path}: no sideways scroll at 375px", page.evaluate("() => document.documentElement.scrollWidth <= innerWidth"))
                page.close()
            pctx.close()

        for role in ROLES:
            allowed = PERMISSIONS[role]
            ctx = browser_context(browser)
            with section(f"{role}: signing in"):
                page, r, seen = visit(ctx, "/admin")
                check(f"{role}: the operator panel asks for a sign-in",
                      page.locator("input[type=password]").count() > 0, page.url)
                page.fill("input[name=username]", role)
                page.fill("input[name=password]", PASSWORD)
                page.locator("form").filter(has=page.locator("input[name=password]")).locator(
                    "button, input[type=submit]").first.click()
                page.wait_for_load_state("load")
                page.wait_for_timeout(500)
                eq(f"{role}: no script error while signing in", seen["errors"], [])
                page.close()

            if role == "owner":
                with section("the panel says when it has lost Relay, and tries its first load again"):
                    page = ctx.new_page()
                    failed = []
                    page.route("**/api/admin/state", lambda route: route.continue_() if failed else (failed.append(1), route.abort()))
                    page.route("**/api/admin/status/stream", lambda route: route.fulfill(status=503, body=""))
                    page.goto(relay.admin_url + "/admin")
                    page.wait_for_function("() => document.getElementById('pillTxt').textContent === 'NOT CONNECTED'", timeout=5000)
                    page.wait_for_function("() => document.getElementById('font').value !== ''", timeout=5000)
                    check("the first load failed once and was tried again", failed == [1])
                    page.close()

            if "admin.open" not in allowed:
                with section(f"{role}: kept out of the operator panel"):
                    page, r, seen = visit(ctx, "/admin")
                    check(f"{role}: /admin sends them home", page.url.rstrip("/").endswith("/home"), page.url)
                    clean(f"{role} /home", r, seen)
                    check(f"{role}: no operator navigation on their page",
                          page.locator("a[data-page]").count() == 0)
                    page.close()
                ctx.close()
                continue

            with section(f"{role}: the operator panel"):
                page, r, seen = visit(ctx, "/admin")
                clean(f"{role} /admin", r, seen)
                eq(f"{role}: the page knows the role's permissions",
                   sorted(page.evaluate("window.RELAY_ME.permissions")), sorted(allowed))
                # Module templates share a document. Duplicate IDs can bind another page's buttons and labels.
                eq(f"{role}: panel element IDs are unique", page.eval_on_selector_all(
                    "[id]", "els => els.map(e => e.id).filter((id, i, ids) => ids.indexOf(id) !== i)"), [])
                shown = set(page.eval_on_selector_all("nav a[data-page]", "as => as.flatMap(a => (a.dataset.pages || a.dataset.page).split(' '))"))
                directory = set(page.locator("#nav [data-destination]").evaluate_all("as => as.map(a => a.dataset.destination)"))
                eq(f"{role}: directory matches the permitted menu including tabs", sorted(directory), sorted(shown))
                want = {name for name, perm in NAV.items() if perm in allowed}
                eq(f"{role}: exactly the pages the role may open are in the menu", sorted(shown & set(NAV)),
                   sorted(want))
                eq(f"{role}: the Start button only for those who may start captions",
                   page.locator("#startBtn").count() > 0, "session.control" in allowed)

            with section(f"{role}: every page in the menu"):
                for name in sorted(shown):
                    seen["errors"].clear(); seen["console"].clear(); seen["failed"].clear()
                    nav_click(page, name)
                    page.wait_for_timeout(400)
                    eq(f"{role} #{name}: no script error", seen["errors"], [])
                    eq(f"{role} #{name}: no console error", seen["console"], [])
                    eq(f"{role} #{name}: no refused or failed request", seen["failed"], [])
                page.close()
            ctx.close()

        # The shell (#434): the same pages through each layout setting and at phone width, plus the menus by keyboard.
        def owner_page(width=1280, height=800):
            octx = browser_context(browser, viewport={"width": width, "height": height})
            page, r, seen = visit(octx, "/admin")
            page.fill("input[name=username]", "owner")
            page.fill("input[name=password]", PASSWORD)
            page.locator("form").filter(has=page.locator("input[name=password]")).locator(
                "button, input[type=submit]").first.click()
            page.wait_for_load_state("load")
            page.wait_for_timeout(500)
            return octx, page, seen

        LAYOUTS = [("inset/icon", {"sb": "inset", "collapse": "icon", "cl": True}),
                   ("flat/offcanvas", {"sb": "sidebar", "collapse": "offcanvas", "cl": False}),
                   ("floating", {"sb": "floating", "collapse": "icon", "cl": False})]
        for label, look in LAYOUTS:
            with section(f"shell: {label}"):
                octx, page, seen = owner_page()
                page.evaluate("l => { const h = document.documentElement; h.dataset.sb = l.sb; h.dataset.collapse = l.collapse; "
                              "h.classList.toggle('cl', l.cl); }", look)
                names = page.eval_on_selector_all("nav a[data-page]", "as => as.map(a => a.dataset.page)")
                check(f"{label}: the menu is there", len(names) >= 10, len(names))
                for name in names:
                    seen["errors"].clear(); seen["console"].clear()
                    page.evaluate("n => { location.hash = n }", name)
                    page.wait_for_timeout(150)
                    eq(f"{label} #{name}: shows its page", page.evaluate(
                        "() => [...document.querySelectorAll('.page:not([hidden])')].map(p => p.dataset.page)"), [name])
                    eq(f"{label} #{name}: marked current", page.evaluate(
                        "() => document.querySelector('#nav a[aria-current=page]').dataset.page"), name)
                    eq(f"{label} #{name}: no script or console error", (seen["errors"], seen["console"]), ([], []))
                check(f"{label}: the page does not scroll sideways", page.evaluate(
                    "() => document.documentElement.scrollWidth <= innerWidth"))
                octx.close()

        # Shared styles (#463): on every page the Owner can open, in each preset, the buttons, fields and text are
        # drawn at the sizes of the token scale (tests/_style_probe.py lists what is left out and why).
        for preset, theme in (("relay", "dark"), ("softpop", "light"), ("tangerine", "dark"), ("brutalist", "light")):
            with section(f"shared styles: {preset} {theme}"):
                octx, page, seen = owner_page()
                page.evaluate("l => { document.documentElement.dataset.preset = l[0]; document.documentElement.dataset.theme = l[1]; }",
                              [preset, theme])
                for name in page.eval_on_selector_all("nav a[data-page]", "as => as.map(a => a.dataset.page)"):
                    page.evaluate("n => { location.hash = n }", name)
                    page.wait_for_timeout(250)
                    eq(f"{preset} #{name}: controls and text on the token scale", page.evaluate(PROBE, EXEMPT), [])
                for path in ("/home", "/admin/flash"):
                    p2 = octx.new_page()
                    p2.goto(BASE + path, wait_until="load")
                    p2.wait_for_timeout(300)
                    eq(f"{preset} {path}: controls and text on the token scale", p2.evaluate(PROBE, EXEMPT), [])
                    p2.close()
                octx.close()

        with section("remote crew: feed a main-bus lane into a channel's mix (#616)"):
            def feeds():
                return json.loads(relay.config_path.read_text(encoding="utf-8")).get("intercom_remote", {}).get("feeds")

            made = relay.owner().post("/api/admin/intercom/channels", json={"name": "Stage"})
            eq("a channel to feed", made.status_code, 200)
            octx, page, seen = owner_page()
            page.evaluate("() => { location.hash = 'intercom-remote' }")
            page.get_by_role("tab", name="Program feed", exact=True).click()
            page.wait_for_selector("#irFeedAdd select")
            check("the page says no feed is set and shows the mixer's lanes",
                  "0 of 32 mixer lanes in use" in page.inner_text("#irMixer"), page.inner_text("#irMixer"))
            page.select_option("#irFeedAdd select >> nth=1", "3")
            page.fill("#irFeedAdd input", "-6")
            page.click("#irFeedAdd button")
            page.wait_for_selector("#irFeeds tbody tr")
            row = page.inner_text("#irFeeds tbody tr")
            check("the feed is listed with its channel, lane and gain", "Stage" in row and "Lane 3" in row, row)
            eq("and its gain", page.input_value("#irFeeds tbody tr input"), "-6")
            check("it waits until a remote phone listens", "Waiting for a remote phone" in row, row)
            eq("it was saved in the module's settings", feeds(), [{"channel": 1, "lane": 3, "gain_db": -6.0}])
            page.reload(wait_until="load")
            page.evaluate("() => { location.hash = 'intercom-remote' }")
            page.get_by_role("tab", name="Program feed", exact=True).click()
            page.wait_for_selector("#irFeeds tbody tr")
            check("and is still there after a reload", "Lane 3" in page.inner_text("#irFeeds tbody tr"))
            page.click("#irFeeds tbody tr button")
            page.wait_for_function("() => !document.querySelector('#irFeeds tbody tr')")
            eq("removing it clears the setting", feeds(), [])
            eq("no script or console error on the page", (seen["errors"], seen["console"]), ([], []))
            octx.close()

        with section("helpers: the computers, what they can do, and every look (#637)"):
            # A helper as config.json keeps one after it has gone: offline, with what it offered and when it was here.
            saved = json.loads(relay.config_path.read_text(encoding="utf-8"))
            saved["helpers"] = {"0123456789abcdef": {
                "name": "FOH <Mac>", "token_hash": "0" * 64, "os": "macos", "version": "2.0.0", "created": 1.0,
                "last_seen": 1760000000.0,
                "capabilities": [{"id": "propresenter", "version": 1, "ops": ["status"],
                                  "label": "ProPresenter: import songs, use its network API"}]}}
            relay.config_path.write_text(json.dumps(saved), encoding="utf-8")
            for width, height in ((1280, 800), (375, 812)):
                octx, page, seen = owner_page(width, height)
                page.evaluate("() => { location.hash = 'helpers' }")
                page.wait_for_selector("#helperList button")
                row = page.inner_text("#helperList tr")
                check(f"{width}px: the computer is listed offline with what it can do and when it was here",
                      all(s in row for s in ("FOH <Mac>", "macOS", "Offline", "ProPresenter: import songs", "2025")), row)
                page.get_by_role("tab", name="Install & pair", exact=True).click()
                page.click("#helperCodeBtn")
                page.wait_for_selector("#helperCmd:not([hidden])")
                check(f"{width}px: the pairing command pins the certificate",
                      page.inner_text("#helperCmd").startswith("relay-helper pair wss://"), page.inner_text("#helperCmd"))
                for preset in ("relay", "softpop", "tangerine", "brutalist"):
                    for theme in ("light", "dark"):
                        page.evaluate("l => { document.documentElement.dataset.preset = l[0]; "
                                      "document.documentElement.dataset.theme = l[1]; }", [preset, theme])
                        eq(f"{width}px {preset} {theme}: sizes are on the token scale", page.evaluate(PROBE, EXEMPT), [])
                        # A section clips what is too wide for it, so ask each one, not only the page.
                        check(f"{width}px {preset} {theme}: nothing runs off the side", page.evaluate(
                            "() => document.documentElement.scrollWidth <= innerWidth && [...document.querySelectorAll("
                            "'#page-helpers section')].every(s => s.scrollWidth <= s.clientWidth)"))
                shots = os.environ.get("RELAY_SHOTS")
                if shots:
                    page.evaluate("() => { document.documentElement.dataset.preset = 'relay'; }")
                    for theme in ("light", "dark"):
                        page.evaluate("t => { document.documentElement.dataset.theme = t }", theme)
                        page.wait_for_timeout(600)      # let the colours finish changing
                        page.screenshot(path=f"{shots}/helpers-{width}-{theme}.png", full_page=True)
                eq(f"{width}px: no script or console error", (seen["errors"], seen["console"]), ([], []))
                octx.close()

        with section("talkback: the operator panel section (#98)"):
            octx, page, seen = owner_page()
            page.evaluate("() => { location.hash = 'talkback' }")
            page.wait_for_selector("#tbLanes .lrow")
            check("a lane is listed with its meter and a Start button", page.locator("#tbLanes .lrow .meter").count() >= 1
                  and page.locator("#tbLanes .lrow button:has-text('Start')").count() >= 1)
            eq("the meter is a labelled meter for screen readers", page.get_attribute("#tbLanes .meter", "role"), "meter")
            check("the meter says what it measures", (page.get_attribute("#tbLanes .meter", "aria-label") or "").startswith("Input level of "))
            check("Start names its lane", (page.get_attribute("#tbLanes .lrow button >> nth=0", "aria-label") or "").startswith("Start "))
            check("every field has a label", page.evaluate(
                "() => [...document.querySelectorAll('#tbLanes input[type=text], #tbLanes select')].every(c => c.labels && c.labels.length)"))
            check("a lane with no audio bus lane says what to do next", "audio bus lane" in page.inner_text("#tbEmpty")
                  or "audio bus is on" in page.inner_text("#tbEmpty"), page.inner_text("#tbEmpty"))
            check("the transcription key line is there", page.inner_text("#tbKey").startswith("Transcription key:"))
            body = page.inner_text("#page-talkback").lower()
            # Saved speakers and the opt-in voice matching arrived with #96, so only the local speech model stays out of the page.
            check("no local-model wording", "local model" not in body and "whisper" not in body, body[:200])
            page.get_by_role("tab", name="Speakers", exact=True).click()
            check("the saved speakers section is there", "saved speakers" in page.inner_text("#page-talkback").lower())
            page.get_by_role("tab", name="Lanes", exact=True).click()
            page.focus("#tbLanes .lrow button >> nth=0")
            check("the buttons take keyboard focus", page.evaluate("() => document.activeElement.tagName") == "BUTTON")
            eq("the page's sizes are on the token scale", page.evaluate(PROBE, EXEMPT), [])
            eq("nothing marked hidden is drawn", page.evaluate(
                "() => [...document.querySelectorAll('#page-talkback [hidden]')].filter(e => e.getClientRects().length).map(e => e.textContent)"), [])
            # a pick made after the page has refreshed itself is the one that is saved
            lane_backend = lambda: relay.owner().get("/api/admin/talkback").json()["talk_lanes"][0]["settings"]["backend"]
            for _ in range(2):
                with page.expect_response(lambda r: r.url.endswith("/api/admin/talkback")):
                    pass
            for pick in ("elevenlabs", ""):
                page.select_option("#tbLanes select[id$='-backend'] >> nth=0", pick)
                page.click("#tbSave")
                page.wait_for_function("() => document.getElementById('tbSave').disabled")
                eq(f"a lane's backend {pick!r} is saved", lane_backend(), pick)
            # keyword alerts (#839): added, edited, turned off and removed from the panel alone
            saved = lambda: relay.owner().get("/api/admin/talkback").json()["alerts"]
            page.get_by_role("tab", name="Keywords", exact=True).click()
            page.click("#tbAlertAdd")
            page.fill("#tbAlerts input[type=text]", "Cue")
            page.fill("#tbAlerts textarea", "stand by\ngo")
            page.click("#tbAlertSave")
            page.wait_for_function("() => document.getElementById('tbAlertSave').disabled")
            eq("an alert is added", [(a["name"], a["phrases"], a["enabled"]) for a in saved()], [("Cue", ["stand by", "go"], True)])
            check("every alert field has a label", page.evaluate(
                "() => [...document.querySelectorAll('#tbAlerts input, #tbAlerts textarea, #tbAlerts select')].every(c => c.labels && c.labels.length)"))
            # sharing and what it does when heard (#840)
            page.check("#tbAlerts label:has-text('Tell the rest of Relay') input")
            page.select_option("#tbAlerts select", "run:captions")
            page.fill("#tbAlerts input[id$='-value']", "Main")
            page.click("#tbAlertSave")
            page.wait_for_function("() => document.getElementById('tbAlertSave').disabled")
            eq("shared, with an action", [(a["share"], a["action"]) for a in saved()], [(True, {"kind": "run", "target": "captions", "value": "Main"})])
            eq("the alert's sizes are on the token scale", page.evaluate(PROBE, EXEMPT), [])
            page.fill("#tbAlerts textarea", "emergency")
            page.uncheck("#tbAlerts .lrow input[type=checkbox] >> nth=0")
            page.click("#tbAlertSave")
            page.wait_for_function("() => document.getElementById('tbAlertSave').disabled")
            eq("edited and turned off", [(a["phrases"], a["enabled"]) for a in saved()], [(["emergency"], False)])
            page.click("#tbAlerts button:has-text('Remove alert')")
            page.click("#tbAlertSave")
            page.wait_for_function("() => document.getElementById('tbAlertSave').disabled")
            eq("and removed", saved(), [])
            eq("no script or console error on the page", (seen["errors"], seen["console"]), ([], []))
            octx.close()

        with section("talkback: the reading page on a phone, a tablet and a booth monitor (#97)"):
            eq("the PIN is set", relay.owner().put("/api/admin/talkback/pin", json={"pin": "246810"}).status_code, 200)
            said = [{"type": "catchup", "epoch": "a1", "reset": False}]
            said += [{"type": "line", "id": n, "seq": n, "ts": 1796660000 + n, "text": f"Camera {n}, hold that shot a moment longer please.",
                      "speaker": "speaker_0" if n % 2 else None, "name": None} for n in range(1, 41)]
            # a reconnect that missed lines (#879)
            said += [{"type": "catchup", "epoch": "a1", "reset": False, "lost": 3}]
            said += [{"type": "speakers", "speakers": [{"id": "speaker_0", "name": "Dana"}]}]
            # an alert's matched words, counted in characters (the emoji is one)
            said += [{"type": "delta", "text": "\U0001F600 stand by now", "marks": [[2, 10]]}]
            body = "".join(f"data: {json.dumps(e)}\n\n" for e in said)
            for label, width, height in (("phone", 375, 812), ("tablet", 820, 1180), ("booth", 1920, 1080)):
                tctx = browser_context(browser, viewport={"width": width, "height": height})
                page = tctx.new_page()
                errors = []
                page.on("pageerror", lambda e: errors.append(str(e)))
                # No lane can listen here (no mic, no key), so the feed's words are served to the page by the browser.
                page.route("**/stream?stream=talkback*", lambda route: route.fulfill(
                    status=200, content_type="text/event-stream", body="retry: 60000\n\n" + body))
                page.goto(VIEWER + "/talkback", wait_until="load")
                page.wait_for_selector("#tbvLock:not([hidden])")
                check(f"{label}: no text before the PIN", "Camera" not in page.inner_text("body"))
                page.fill("#tbvPin", "000000")
                page.click("#tbvLock button")
                page.wait_for_function("() => document.getElementById('tbvErr').textContent")
                page.fill("#tbvPin", "246810")
                page.click("#tbvLock button")
                page.wait_for_selector("#tbvLines li >> nth=39")
                eq(f"{label}: a named speaker is named", page.inner_text("#tbvLines li >> nth=0 >> .tbv-who"), "Dana:")
                eq(f"{label}: an unplaced line has no name", page.locator("#tbvLines li >> nth=1 >> .tbv-who").text_content(), "")
                eq(f"{label}: missed lines are said so", page.inner_text("#tbvLines .tbv-missed"), "3 lines were missed.")
                eq(f"{label}: lines already said are not read out", page.locator("#tbvSay p").all_text_contents(), ["3 lines were missed."])
                page.wait_for_selector("#tbvPartial mark")
                eq(f"{label}: an alert's words are marked", page.inner_text("#tbvPartial mark"), "stand by")
                check(f"{label}: no sideways scroll", page.evaluate("() => document.documentElement.scrollWidth <= innerWidth"))
                at_bottom = "() => { const s = document.getElementById('tbvScroll'); return s.scrollHeight - s.scrollTop - s.clientHeight < 40; }"
                page.wait_for_function(at_bottom)
                size = "() => parseFloat(getComputedStyle(document.querySelector('#tbvLines li')).fontSize)"
                before = page.evaluate(size)
                check(f"{label}: the text is large", before >= 22, before)
                page.click("#tbvBigger")
                check(f"{label}: and can be made larger", page.evaluate(size) > before)
                page.evaluate("() => { document.getElementById('tbvScroll').scrollTop = 0; }")
                page.wait_for_selector("#tbvJump:not([hidden])")
                page.click("#tbvJump")
                page.wait_for_function(at_bottom)
                check(f"{label}: Jump to live goes back down and leaves", page.locator("#tbvJump").is_hidden())
                eq(f"{label}: no script error", errors, [])
                tctx.close()

        with section("Session health: live feeds and diagnostics"):
            octx, page, seen = owner_page()
            nav_click(page, "health")
            page.wait_for_selector("#translationPanel:not([hidden])")
            page.wait_for_selector("#feedBox .empty")
            page.wait_for_selector("#translationBox .empty")
            source, translated = (page.locator(selector).bounding_box() for selector in ("#feedBox", "#translationBox"))
            check("source and translation start level", abs(source["y"] - translated["y"]) < 1)
            target = page.input_value("#feedSel")
            page.uncheck("#feedScroll")
            page.check("#feedHistory")
            page.select_option("#feedSel", "")
            check("source only keeps the transcript", page.locator("#feedBox").is_visible()
                  and page.locator("#translationPanel").is_hidden())
            page.select_option("#feedSel", target)
            page.wait_for_selector("#translationBox .empty")
            check("changing languages resumes the live feeds", page.is_checked("#feedScroll"))
            page.click(".sound-check summary")
            eq("audio check controls fit the token scale", page.evaluate(PROBE, EXEMPT), [])
            page.click("#noSound button")
            page.wait_for_selector("#noSound .nosound-steps")
            check("diagnostics do not replace the transcript", page.locator("#feedBox").is_visible())
            eq("monitor and diagnostics have no script errors", seen["errors"], [])
            octx.close()

        with section("Audio tasks: tab navigation preserves unsaved settings"):
            octx, page, seen = owner_page()
            nav_click(page, "audio")
            page.locator("#audio-source-tab").press("ArrowRight")
            page.wait_for_selector("#mtAdd")
            page.click("#audio-mix-tab")
            page.fill("#mrTarget", "-19.5")
            page.locator("#audio-mix-tab").press("End")
            page.wait_for_selector("#lvSave")
            page.locator("#audio-log-tab").press("ArrowLeft")
            eq("returning to stream mix keeps the draft", page.input_value("#mrTarget"), "-19.5")
            nav_click(page, "audiobus")
            page.click("#bus-routing-tab")
            check("lanes and outputs share the save action", all(page.locator(selector).is_visible()
                  for selector in ("#abAddLane", "#abAddOut", "#abSave")))
            page.click("#bus-matrix-tab")
            check("matrix has its own tab", page.locator("#bus-matrix").is_visible()
                  and page.locator("#abSave").is_hidden())
            eq("audio tasks have no script errors", seen["errors"], [])
            octx.close()

        with section("shell: phone width"):
            octx, page, seen = owner_page(375, 812)
            check("phone: the sidebar starts closed", page.evaluate(
                "() => document.getElementById('aside').getBoundingClientRect().right <= 0"))
            page.click("#sbToggle")
            page.wait_for_timeout(300)
            check("phone: the toggle opens the drawer", page.evaluate(
                "() => document.getElementById('aside').getBoundingClientRect().left >= 0"))
            nav_click(page, "audio")
            page.wait_for_timeout(300)
            check("phone: choosing a page closes the drawer", page.evaluate(
                "() => document.getElementById('aside').getBoundingClientRect().right <= 0"))
            eq("phone: and shows the page", page.evaluate("() => location.hash"), "#audio")
            check("phone: no sideways scroll", page.evaluate("() => document.documentElement.scrollWidth <= innerWidth"))
            page.click("#sbToggle")
            page.keyboard.press("Escape")
            page.wait_for_timeout(300)
            check("phone: Escape closes the drawer", page.evaluate(
                "() => document.getElementById('aside').getBoundingClientRect().right <= 0"))
            octx.close()

        with section("narrow phone: the panel and its tables fit"):
            octx, page, seen = owner_page(320, 812)
            for name in ("ndi", "security"):
                page.evaluate("name => { location.hash = name; }", name)
                panel = page.locator("#page-" + name)
                panel.wait_for(state="visible")
                check(f"{name}: the panel does not scroll sideways", page.locator("#inset").evaluate(
                    "el => el.scrollWidth <= el.clientWidth"))
            page.locator("#secLimits tr").first.wait_for(state="visible")
            check("security: long upload paths wrap inside the limits table", page.locator("#secLimits").evaluate(
                "el => { const box = el.closest('.tablescroll'); return box.scrollWidth <= box.clientWidth; }"))
            octx.close()

        with section("operator tasks: find controls and keep editors independent"):
            octx, page, seen = owner_page()
            page.evaluate("location.hash = 'users'")
            page.fill("#page-users .page-find input", "Trusted devices")
            page.locator("#page-users .page-matches button").last.click()
            eq("find reveals the matching task", page.inner_text("#page-users .task-tabs [aria-selected=true]"), "Trusted devices")
            page.locator("#page-users .task-tabs [aria-selected=true]").press("Home")
            eq("Home selects the first available task", page.inner_text("#page-users .task-tabs [aria-selected=true]"), "People")
            page.evaluate("location.hash = 'modules'")
            page.wait_for_selector("#moduleList button")
            page.fill("#moduleSearch", "talkback")
            page.locator("#moduleList button").filter(has_text="Talkback").first.click()
            check("module selection keeps its real switch", page.locator("#moduleDetail .switch:has(input[type=checkbox])").is_visible())
            page.evaluate("location.hash = 'appearance'")
            page.click("#viewer-ovPresets [data-p=slate]")
            page.get_by_role("tab", name="Position & size", exact=True).click()
            page.locator("#viewer-ovFont").press("ArrowRight")
            size = page.input_value("#viewer-ovFont")
            page.fill("#viewer-ovName", "Test display")
            page.click("#viewer-ovSave")
            page.wait_for_selector("#viewer-ovList button")
            check("viewer uses display wording", "overlay" not in page.inner_text("#page-appearance").lower())
            page.evaluate("location.hash = 'overlay'")
            page.locator("#ovList tr").filter(has_text="Test display").get_by_role("button", name="Edit").click()
            eq("the saved display is editable from both pages", page.input_value("#ovFont"), size)
            page.evaluate("location.hash = 'blocklist'")
            page.fill("#blocklist", "nino\nred light")
            page.fill("#blockSample", "Niño, red light and red lights")
            eq("preview handles accents and whole phrases", page.text_content("#blockPreview"), ", and red lights")
            page.click("#revertBlocklist")
            check("revert restores the saved terms", "red light" not in page.input_value("#blocklist"))
            eq("no script or console error on the page", (seen["errors"], seen["console"]), ([], []))
            octx.close()

        with section("shell: keyboard, preferences and the palette"):
            octx, page, seen = owner_page()
            nav_click(page, "modules")
            tab_title = page.evaluate(TAB_TITLE, "users")
            page.locator("#page-modules .pagetabs").get_by_role("tab", name=tab_title, exact=True).click()
            page.wait_for_selector("#page-users:not([hidden])")
            check("switching system tabs updates the directory", page.locator(
                "#nav .directory-group a[data-destination=users][aria-current=page]").is_visible())
            page.keyboard.press("Control+k")
            page.wait_for_timeout(200)
            check("Ctrl K opens the palette", page.locator("#pal.on").count() == 1)
            page.keyboard.type("audit")
            page.wait_for_timeout(150)
            eq("the palette lists the matching page", page.locator("#res a").all_inner_texts(), ["Audit log"])
            page.keyboard.press("Enter")
            page.wait_for_timeout(300)
            eq("Enter goes to it", page.evaluate("() => location.hash"), "#audit")
            check("and closes the palette", page.locator("#pal.on").count() == 0)
            page.keyboard.press("Control+k")
            page.keyboard.type("zzzz")
            eq("no match says so", page.locator("#res .none").inner_text(), "No results found.")
            page.keyboard.press("Escape")
            check("Escape closes the palette", page.locator("#pal.on").count() == 0)

            page.click("#lookBtn")
            page.wait_for_timeout(250)
            check("the Preferences button opens the popover", page.locator(".pop.pp.in").count() == 1)
            eq("the button says it is open", page.get_attribute("#lookBtn", "aria-expanded"), "true")
            page.click(".pop [data-k=ui_preset], #selP")
            page.click(".pop .mi:has-text('Brutalist')")
            page.wait_for_timeout(300)
            eq("choosing a preset applies it", page.evaluate("() => document.documentElement.dataset.preset"), "brutalist")
            page.click(".pop [data-k=ui_mode][data-v=light]")
            eq("choosing light applies it", page.evaluate("() => document.documentElement.dataset.theme"), "light")
            page.keyboard.press("Escape")
            page.wait_for_timeout(250)
            check("Escape closes the popover", page.locator(".pop").count() == 0)
            eq("and returns focus to the button", page.evaluate("() => document.activeElement.id"), "lookBtn")
            page.wait_for_timeout(300)
            page.reload(wait_until="load")
            eq("the choice survives a reload", page.evaluate(
                "() => [document.documentElement.dataset.preset, document.documentElement.dataset.theme]"), ["brutalist", "light"])
            page.click("#lookBtn")
            page.wait_for_timeout(250)
            page.click("#rst")
            page.wait_for_timeout(400)
            page.reload(wait_until="load")
            eq("Restore Defaults puts the Relay look back", page.evaluate(
                "() => [document.documentElement.dataset.preset, document.documentElement.dataset.theme]"), ["relay", "dark"])

            page.click("#acctBtn")
            page.wait_for_timeout(200)
            check("the account menu has Account and Sign out", page.locator(".pop .mi").all_inner_texts() == ["Account", "Sign out"])
            page.click(".pop .mi:has-text('Sign out')")
            page.wait_for_load_state("load")
            check("Sign out signs out", page.locator("input[type=password]").count() > 0, page.url)
            octx.close()

        # A server of its own: its modules are switched off and on, and one account may not see the Network page.
        with section("the palette and the tabs inside pages, and a phone's folded tabs (#1208)"), \
                Live(config={"security": ROOMY, "modules": {m: {"enabled": True} for m in ("unifi", "signage", "signage_web")}}) as nav:
            boss = nav.owner()

            def panel(client, width=1440, height=900):
                nctx = browser_context(browser, viewport={"width": width, "height": height})
                nctx.add_cookies([{"name": c.name, "value": c.value, "url": nav.admin_url} for c in client.cookies.jar])
                page = nctx.new_page()
                seen = watch(page)
                page.goto(nav.admin_url + "/admin", wait_until="load")
                page.wait_for_selector(".page:not([hidden])")
                return nctx, page, seen

            def found(page, query):
                page.keyboard.press("Control+k")
                page.keyboard.type(query)
                hits = page.locator("#res a").all_inner_texts()
                page.keyboard.press("Escape")
                return hits

            for width, height in ((1440, 900), (390, 844)):
                nctx, page, seen = panel(boss, width, height)
                for query, tab, title in (("UniFi console", "unifi_console", "UniFi console"), ("Internet", "unifi", "Internet"),
                                          ("Wi-Fi", "unifi_wifi", "Wi-Fi and who's on"), ("Web & YouTube", "signageweb", "Web & YouTube")):
                    page.keyboard.press("Control+k")
                    page.keyboard.type(query)
                    page.keyboard.press("Enter")
                    chosen = f".page:not([hidden]) [data-tab={tab}][aria-selected=true]"
                    page.wait_for_selector(chosen, state="attached")
                    eq(f"{width}px {query}: opens its tab", page.locator(chosen).text_content().strip(), title)
                    page.reload(wait_until="load")
                    page.wait_for_selector(chosen, state="attached")
                    check(f"{width}px {query}: is still open after a reload", True)
                hits = found(page, "UniFi")
                eq(f"{width}px: the product's name finds each of its tabs", len(hits), 4)
                eq(f"{width}px: no script or console error", (seen["errors"], seen["console"]), ([], []))
                nctx.close()

            racks = {t: h for t, h in ((t, boss.get("/admin").text.count(f">{t}</")) for t in ("Racks", "Rack layout"))}
            check("the System page and the Network tab for racks have different names", all(racks.values()), racks)

            # A viewer may look at every module's page (a member never opens the panel), but not at core's settings pages.
            nctx, page, seen = panel(nav.user("viewer"))
            eq("a viewer finds the tabs they may open", len(found(page, "UniFi")), page.locator("#nmTabs [data-tab^=unifi]").count())
            eq("and none of the pages they may not", [found(page, q) for q in ("Credentials", "AI models", "Appearance")], [[], [], []])
            nctx.close()
            boss.post("/api/admin/modules/unifi", json={"enabled": False})
            nctx, page, seen = panel(boss)
            eq("a module that is off is not found", found(page, "UniFi"), [])
            boss.post("/api/admin/modules/unifi", json={"enabled": True})
            page.reload(wait_until="load")
            page.wait_for_selector(".page:not([hidden])")
            eq("and is once it is on again", len(found(page, "UniFi")), 4)
            nctx.close()

            nctx, page, seen = panel(boss, 320, 720)
            page.evaluate("() => { location.hash = 'network/unifi_console' }")
            page.wait_for_selector("#ufHost")
            box = page.locator("#ufHost").bounding_box()
            check("320x720: the console's first field is on the first screen", box["y"] + box["height"] <= 720, box)
            now = page.locator("#page-network > .tabs-now")
            eq("each bar is one button naming where you are", [t.strip() for t in now.all_inner_texts()], ["Network", "UniFi console"])
            now.nth(1).focus()
            page.keyboard.press("Enter")
            eq("the page's button opens all of its tabs", page.locator("#nmTabs [role=tab]:visible").count(), page.locator("#nmTabs [role=tab]").count())
            eq("on the chosen one", page.evaluate("() => document.activeElement.dataset.tab"), "unifi_console")
            page.keyboard.press("Escape")
            check("Escape shuts it and gives the focus back", page.locator("#nmTabs").is_hidden()
                  and page.evaluate("() => document.activeElement === document.querySelectorAll('#page-network > .tabs-now')[1]"))
            now.nth(0).click()
            siblings = page.evaluate("() => JSON.parse(document.querySelector(\"#nav a[data-pages~=network]\").dataset.tabs).map(t => t[1])")
            bar = page.locator("#page-network .pagetabs")
            eq("the System button leads to every sibling page", bar.locator("[role=tab]:visible").all_inner_texts(), siblings)
            bar.get_by_role("tab", name="Rack layout", exact=True).click()
            page.wait_for_selector("#page-racks:not([hidden])")
            eq("and the focus is on the new page's button", page.evaluate("() => document.activeElement.textContent"), "Rack layout")
            check("no sideways scroll", page.evaluate("() => document.documentElement.scrollWidth <= innerWidth"))
            eq("no script or console error", (seen["errors"], seen["console"]), ([], []))
            nctx.close()

        # A server of its own, so what this section does to the talkback lanes is not seen by the others.
        with section("talkback: naming a speaker on the operator panel"), \
                Live(config={"security": ROOMY, "modules": {"talkback": {"enabled": True}}}) as solo:
            boss = solo.owner()
            octx = browser_context(browser, viewport={"width": 1280, "height": 800})
            octx.add_cookies([{"name": c.name, "value": c.value, "url": solo.admin_url} for c in boss.cookies.jar])
            page = octx.new_page()
            errors = []
            page.on("pageerror", lambda e: errors.append(str(e)))
            state = boss.get("/api/admin/talkback").json()
            state["talk_lanes"][0].update(speakers=[{"id": "speaker_0", "name": ""}],
                                          lines=[{"ts": 1, "text": "Stand by.", "speaker": "speaker_0"}])
            sent = []
            # no transcription backend runs here, so the page is given a voice to name
            page.route("**/api/admin/talkback", lambda route: route.fulfill(json=state))
            page.route("**/speakers/speaker_0", lambda route: (sent.append(route.request.post_data_json), route.fulfill(json={})))
            page.goto(solo.admin_url + "/admin#talkback", wait_until="load")
            page.wait_for_selector("#tbLanes li:has-text('Speaker 1: Stand by.')")
            save = page.locator("#tbLanes button:has-text('Save name')")
            check("there is nothing to save until a name is typed", save.is_disabled())
            page.fill("#tbLanes input[id$='-sp-speaker_0']", "Alex")
            save.click()
            page.wait_for_selector("#tbLanes button:has-text('Saved')")
            eq("the typed name is sent", sent, [{"name": "Alex"}])
            eq("no script error on the page", errors, [])
            octx.close()

        # A server of its own, with the crew module on.
        with section("talkback: a member's lanes on the crew page (#843)"), \
                Live(config={"security": ROOMY, "modules": {"talkback": {"enabled": True}, "crew": {"enabled": True}}}) as crew:
            boss = crew.owner()
            lane = boss.get("/api/admin/talkback").json()["talk_lanes"][0]["id"]
            member = crew.user("member")
            who = member.get("/api/admin/me").json()["user"]["id"]
            tctx = browser_context(browser, viewport={"width": 375, "height": 812})
            tctx.add_cookies([{"name": c.name, "value": c.value, "url": crew.admin_url} for c in member.cookies.jar])
            page = tctx.new_page()
            errors = []
            page.on("pageerror", lambda e: errors.append(str(e)))
            page.route("**/talkback/member/stream*", lambda route: route.fulfill(
                status=200, content_type="text/event-stream", body="retry: 60000\n\n" + body))
            page.goto(crew.admin_url + "/crew#talkback", wait_until="load")
            page.wait_for_selector("#tbvNone:not([hidden])")
            check("someone on no lane is told so and sees no text", "Camera" not in page.inner_text("#tbv"))
            eq("added to a lane", boss.put(f"/api/admin/talkback/lanes/{lane}/members", json={"members": [who]}).status_code, 200)
            page.reload(wait_until="load")
            page.wait_for_selector("#tbvLines li >> nth=39")
            eq("their lane's text is read", page.inner_text("#tbvLines li >> nth=0 >> .tbv-who"), "Dana:")
            eq("and the missed lines are said so", page.inner_text("#tbvLines .tbv-missed"), "3 lines were missed.")
            check("no sideways scroll", page.evaluate("() => document.documentElement.scrollWidth <= innerWidth"))
            eq("only the Talkback tab is marked current", page.evaluate(
                "() => [...document.querySelectorAll('[role=tab][aria-selected=true]')].map(t => t.innerText.trim())"), ["Talkback"])
            page.click("[role=tab]:not([data-tab=talkback]) >> nth=0")
            page.wait_for_function("() => !document.querySelector('#tbvLines li')")
            # The same lane as a read-only channel of the chat (#716).
            page.route("**/crew/api/chat/talkback*", lambda route: route.fulfill(
                status=200, content_type="text/event-stream", body="retry: 60000\n\n" + body))
            page.click("[role=tab][data-tab=chat]")
            page.select_option("#chatChannel", f"talkback:{lane}")
            page.wait_for_selector("#chatList li >> nth=39")
            check("the lane's lines are in the chat, with who said them",
                  page.inner_text("#chatList li >> nth=0 >> .chat-who").startswith("Dana · "))
            check("missed lines are said so in the chat", "3 lines were missed." in page.inner_text("#chatList"))
            eq("a half-said line is shown", page.locator("#chatList li[aria-hidden]").count(), 1)
            # the same, with the line then dropped unfinished (#877)
            page.select_option("#chatChannel", "team")
            page.unroute("**/crew/api/chat/talkback*")
            page.route("**/crew/api/chat/talkback*", lambda route: route.fulfill(
                status=200, content_type="text/event-stream", body="retry: 60000\n\n" + body + 'data: {"type": "delta", "text": ""}\n\n'))
            page.select_option("#chatChannel", f"talkback:{lane}")
            page.wait_for_selector("#chatList li >> nth=40")
            page.wait_for_function("() => !document.querySelector('#chatList li[aria-hidden]')")
            check("there is no box to write in", not page.is_visible("#chatForm") and not page.is_visible("#chatPush"))
            check("no sideways scroll in the chat", page.evaluate("() => document.documentElement.scrollWidth <= innerWidth"))
            if os.environ.get("RELAY_SHOT"):
                page.screenshot(path=os.environ["RELAY_SHOT"])
            page.select_option("#chatChannel", "team")
            page.wait_for_selector("#chatForm", state="visible")
            eq("and none of it is left in the team channel", page.locator("#chatList [data-ts]").count(), 0)
            eq("no script error", errors, [])
            tctx.close()

            # Two members ticked before the first has come back (#878).
            actx = browser_context(browser)
            actx.add_cookies([{"name": c.name, "value": c.value, "url": crew.admin_url} for c in boss.cookies.jar])
            page = actx.new_page()
            lane_of = lambda: boss.get("/api/admin/talkback").json()["talk_lanes"][0]
            eq("the lane starts with nobody", boss.put(f"/api/admin/talkback/lanes/{lane}/members", json={"members": []}).status_code, 200)
            page.goto(crew.admin_url + "/admin#talkback", wait_until="load")
            boxes = "#tbLanes [role=group][aria-label^='Members of'] input"
            page.wait_for_selector(f"{boxes} >> nth=1")
            page.evaluate("s => [...document.querySelectorAll(s)].slice(0, 2).forEach(b => b.click())", boxes)
            check("both ticks are kept", wait_for(lambda: len(lane_of()["members"]) == 2), lane_of()["members"])
            actx.close()

        with section("NDI: a feed is added from the Going out tab (#1048)"):
            octx, page, seen = owner_page()
            page.evaluate("() => { location.hash = 'ndi' }")
            page.get_by_role("tab", name="Going out", exact=True).click()
            # A feed can only be added where the NDI runtime is installed, which no CI runner has.
            if relay.owner().get("/api/admin/ndi").json()["available"]:
                page.fill("#ndiRtName", "Lobby TV")
                page.click("#ndiRtAdd")
                page.wait_for_selector("#ndiRtNone", state="hidden")
                eq("the feed is saved", [o["name"] for o in json.loads(relay.config_path.read_text(encoding="utf-8"))["ndi"]["router_outputs"]], ["Lobby TV"])
                check("and its route editor is drawn", page.locator("#ndiRtGrid").is_visible())
            else:
                print("  (no NDI runtime here: adding a feed was not checked)")
            eq("no script or console error on the page", (seen["errors"], seen["console"]), ([], []))
            octx.close()

        with section("Videohub: the side panel is drawn once a preset is saved (#1048)"), videohub() as port, \
                Live(config={"security": ROOMY, "modules": {"blackmagic": {"enabled": True}},
                             "blackmagic": {"devices": [{"id": "hub", "name": "Hub", "kind": "videohub", "host": "127.0.0.1", "port": port, "enabled": True}]}}) as video:
            boss = video.owner()
            check("the router connects", wait_for(lambda: boss.get("/api/admin/blackmagic").json()["connected"] == 1))
            made = boss.post("/api/admin/blackmagic/videohub/presets", json={"device": "hub", "name": "Sunday"})
            eq("a preset is saved, and says how many outputs it holds", made.json()["devices"][0]["presets"][0]["outputs"], 2)
            octx = browser_context(browser, viewport={"width": 1280, "height": 800})
            octx.add_cookies([{"name": c.name, "value": c.value, "url": video.admin_url} for c in boss.cookies.jar])
            page = octx.new_page()
            seen = watch(page)
            page.goto(video.admin_url + "/admin#blackmagic", wait_until="load")
            page.wait_for_selector("#bmDrawer >> text=All routes, presets and labels")
            check("the preset is listed with its size", "2 outputs" in page.text_content("#bmDrawer"), page.text_content("#bmDrawer"))
            eq("no script or console error on the page", (seen["errors"], seen["console"]), ([], []))
            octx.close()

        with section("parent paging: a room page's warning goes once a read works again"), \
                Live(config={"security": ROOMY, "modules": {"parent_paging": {"enabled": True}}}) as kids:
            boss = kids.owner()
            room = boss.post("/api/admin/parent-paging/rooms", json={"location_id": "301", "name": "Room 3"}).json()["room"]
            path = boss.get(f"/api/admin/parent-paging/rooms/{room['id']}/link").json()["path"]
            pctx = browser_context(browser, viewport={"width": 375, "height": 812})
            page = pctx.new_page()
            errors, reads = [], []
            page.on("pageerror", lambda e: errors.append(str(e)))
            good = {"room": "Room 3", "mode": "queue", "note": "", "pages": [],
                    "kids": [{"id": "1", "name": "Emma S.", "code": "X7K", "page": ""}]}
            page.route("**/paging/*/state", lambda route: (reads.append(1), route.fulfill(
                json=dict(good, note="Could not reach Planning Center.") if len(reads) == 1 else good)))
            page.goto(kids.admin_url + path, wait_until="load")
            page.wait_for_selector("#note:not([hidden])")
            page.click("text=Page parent")
            page.evaluate("() => document.dispatchEvent(new Event('visibilitychange'))")   # the page reads again
            page.wait_for_selector("#note", state="hidden")
            eq("the question is still open after the read", page.locator("button:has-text('Page X7K')").count(), 1)
            eq("no script error on the room page", errors, [])
            pctx.close()

        with section("UPS: a button that does not exist is named, and the saved community can be cleared (#1052)"), \
                Live(config={"security": ROOMY, "modules": {"ups": {"enabled": True}},
                             "ups": {"button": "Power", "community": "a" * 8}}) as power:
            boss = power.owner()
            octx = browser_context(browser, viewport={"width": 1280, "height": 800})
            octx.add_cookies([{"name": c.name, "value": c.value, "url": power.admin_url} for c in boss.cookies.jar])
            page = octx.new_page()
            seen = watch(page)
            page.goto(power.admin_url + "/admin#ups", wait_until="load")
            page.click("text=Watched units")
            page.wait_for_selector("#upsNoButton")
            check("the missing button is named", "named Power" in page.text_content("#upsNoButton"), page.text_content("#upsNoButton"))
            eq("and stays picked, to be changed by choice", page.input_value("#upsButton"), "Power")
            page.select_option("#upsButton", "")
            page.check("#upsForget")
            page.click("#upsSave")
            page.wait_for_selector("#upsNoButton", state="hidden")
            eq("the community is cleared", boss.get("/api/admin/ups").json()["has_community"], False)
            eq("no script or console error on the page", (seen["errors"], seen["console"]), ([], []))
            octx.close()

        with section("panels: feeds changed at the screen can be put back, and a layout offers its timer settings"), \
                Live(config={"security": ROOMY}) as wall:
            boss = wall.owner()
            screen = wall.viewer()
            pid = "a" * 32
            report = {"id": pid, "name": "Lobby", "version": "0.2.0", "panes": 4, "feeds": [{"stream": "status"}]}
            screen.post("/api/panels/checkin", json=report)
            boss.post(f"/api/admin/panels/{pid}", json={"feeds": [{"stream": "status"}]})
            screen.post("/api/panels/checkin", json=dict(report, feed_rev=1))
            screen.post("/api/panels/checkin", json=dict(report, feed_rev=1, feeds=[{"stream": "transcription"}]))
            octx = browser_context(browser, viewport={"width": 1280, "height": 900})
            octx.add_cookies([{"name": c.name, "value": c.value, "url": wall.admin_url} for c in boss.cookies.jar])
            page = octx.new_page()
            seen = watch(page)
            page.goto(wall.admin_url + "/admin#panels", wait_until="load")
            page.click("#page-panels >> text=Lobby")
            page.check("text=Put back the feeds set here")
            with page.expect_request(lambda r: r.method == "POST" and r.url.endswith(pid)) as sent:
                page.click("#dFoot button:has-text('Save')")
            eq("the same feed is sent again", sent.value.post_data_json.get("feeds"), [{"stream": "status"}])
            page.click("#page-panels >> text=Lobby")
            page.check("label:has-text('Layout') input")
            check("a layout without the clock has no timer settings", not page.locator("h3:has-text('Timers')").is_visible())
            boss.post(f"/api/admin/panels/{pid}", json={"feeds": [{"stream": "clock", "at": [0, 0, 6, 4]}, {"stream": "status", "at": [6, 0, 6, 4]}]})
            page.reload(wait_until="load")
            page.click("#page-panels >> text=Lobby")
            check("a layout with the clock in a pane has them", page.locator("h3:has-text('Timers')").is_visible())
            eq("no script or console error on the page", (seen["errors"], seen["console"]), ([], []))
            octx.close()

        # Signage, the phone tables and Command Center (#1204, #1207, #1210).
        SAVED = [{"id": f"link{i}", "name": f"Lobby welcome page {i}", "kind": "web",
                  "url": f"http://192.0.2.10:8080/signage/lobby/welcome-and-notices/page?building=main&screen={i}",
                  "check": {"state": "blocked", "note": "The site could not be reached from this computer. Check the address, then check it again."}}
                 for i in range(1, 6)]
        PHONES = [{"id": i, "user": f"Volunteer {i}", "name": "iPhone", "signed_in": "2026-12-01T10:00:00Z",
                   "last_seen": "2026-12-20T10:00:00Z", "renews_at": "2027-12-20T10:00:00Z", "status": "active"} for i in range(1, 6)]
        # Whether both elements are wholly inside the window's width, and nothing between the two and the page scrolls sideways.
        FITS = """([a, b]) => [a, b].every(e => { const r = e.getBoundingClientRect(); if (r.left < 0 || r.right > innerWidth || !r.width) return false;
            for (let p = e; p; p = p.parentElement) if (p.clientWidth && p.scrollWidth > p.clientWidth + 1 && getComputedStyle(p).display !== 'inline') return false;
            return true; })"""
        with Live(config={"security": ROOMY, "signage_web": {"links": SAVED},
                          "modules": {m: {"enabled": True} for m in ("signage", "signage_web", "intercom", "mcp")}}) as lobby:
            boss = lobby.owner()
            loop = boss.post("/api/admin/signage/playlists", json={"name": "Lobby loop"}).json()
            for i in range(1, 6):
                boss.post("/api/admin/signage/screens", json={"name": f"Lobby TV {i}", "slug": f"lobby-{i}"})
                boss.post("/api/admin/users", json={"username": f"volunteer{i}", "name": f"Volunteer {i}", "role": "operator", "password": PASSWORD})

            def screens():
                return {s["slug"]: s for s in boss.get("/api/admin/signage").json()["screens"]}

            def panel(client, page_id, width, height, **kwargs):
                pctx = browser_context(browser, viewport={"width": width, "height": height}, reduced_motion="reduce", **kwargs)
                pctx.add_cookies([{"name": c.name, "value": c.value, "url": lobby.admin_url} for c in client.cookies.jar])
                pctx.route("**/api/admin/intercom/phones", lambda route: route.fulfill(json={"phones": PHONES}))
                page = pctx.new_page()
                page.set_default_timeout(5000)
                seen = watch(page)
                page.goto(lobby.admin_url + "/admin#" + page_id, wait_until="load")
                return pctx, page, seen

            for width in (320, 390):
                with section(f"records on a {width}px phone: the name stays with its action, by touch and by keyboard (#1204)"):
                    pctx, page, seen = panel(boss, "signage", width, 844, has_touch=True)
                    for page_id, rows, called, action in (
                            ("signage", "#sgScreens tr", "Lobby TV {}", "Edit Lobby TV {}"),
                            ("signage/signageweb", "#swList .lrow", "Lobby welcome page {}", "Check again: Lobby welcome page {}"),
                            ("users", "#userList tr", "Volunteer {}", "Edit Volunteer {}"),
                            ("intercom-phones", "#icPhones tr", "Volunteer {}", "Sign out iPhone of Volunteer {}")):
                        page.evaluate("h => { location.hash = h; }", page_id)
                        for i in range(1, 6):
                            row = page.locator(rows).filter(has_text=called.format(i))
                            act = row.get_by_role("button", name=action.format(i), exact=True)
                            act.wait_for(state="visible")
                            name = row.get_by_text(called.format(i), exact=True).first
                            check(f"{page_id} {i}: name and action are both in view", page.evaluate(
                                FITS, [name.element_handle(), act.element_handle()]))
                    page.evaluate("location.hash = 'signage/signageweb'")
                    third = page.locator("#swList .lrow").filter(has_text="Lobby welcome page 3")
                    for said in ("screen=3", "The site could not be reached"):
                        check(f"a saved link shows its {said}", third.get_by_text(said).evaluate(
                            "e => e.scrollWidth <= e.clientWidth && e.getBoundingClientRect().right <= innerWidth && getComputedStyle(e).textOverflow !== 'ellipsis'"))
                    page.evaluate("location.hash = 'signage'")
                    page.get_by_role("button", name="Edit Lobby TV 4", exact=True).tap()
                    eq("a touch opens the screen it names", page.input_value("#sgScreenSlug"), "lobby-4")
                    page.click("#sgScreenCancel")
                    page.get_by_role("button", name="Delete Lobby TV 2", exact=True).focus()
                    here = "document.activeElement.getAttribute('aria-label') || document.activeElement.textContent"
                    stops = []
                    while len(stops) < 6 and (not stops or stops[-1] != "Edit Lobby TV 3"):
                        page.keyboard.press("Tab")
                        stops.append(page.evaluate(here))
                    # In the order they are seen: the addresses under screen 2 (one per network), then screen 3's own buttons.
                    eq("Tab goes down the cards as they are drawn", [s for s in stops if not s.endswith("/lobby-2")],
                       ["Preview Lobby TV 3", "Edit Lobby TV 3"])
                    page.evaluate("() => { document.querySelector('#sgScreens tr').dataset.old = '1'; document.dispatchEvent(new Event('relay:config')); }")
                    page.wait_for_function("() => { const r = document.querySelector('#sgScreens tr'); return r && !r.dataset.old; }")
                    eq("the list drawn again keeps the place", page.evaluate(here), "Edit Lobby TV 3")
                    page.keyboard.press("Enter")
                    eq("the keyboard opens the screen it is on", page.input_value("#sgScreenSlug"), "lobby-3")
                    page.fill("#sgScreenName", f"Lobby TV 3 at {width}")
                    page.locator("#sgScreenName").press("Enter")
                    page.locator("#sgScreenForm").wait_for(state="hidden")
                    eq("only that screen changed", sorted(s["name"] for s in screens().values()),
                       ["Lobby TV 1", "Lobby TV 2", f"Lobby TV 3 at {width}", "Lobby TV 4", "Lobby TV 5"])
                    boss.put(f"/api/admin/signage/screens/{screens()['lobby-3']['id']}", json={"name": "Lobby TV 3", "slug": "lobby-3"})
                    page.evaluate("location.hash = 'users'")
                    page.get_by_role("button", name="Edit Volunteer 4", exact=True).tap()
                    eq("a touch opens the person it names", page.input_value("#editUserName"), "Volunteer 4")
                    eq("no script or console error on the page", (seen["errors"], seen["console"]), ([], []))
                    pctx.close()

            for width in (768, 1440):
                with section(f"records at {width}px are still tables to compare (#1204)"):
                    pctx, page, seen = panel(boss, "signage", width, 900)
                    for page_id, body in (("signage", "#sgScreens"), ("users", "#userList"), ("intercom-phones", "#icPhones")):
                        page.evaluate("h => { location.hash = h; }", page_id)
                        page.locator(body + " tr").first.wait_for(state="visible")
                        eq(f"{page_id}: rows, cells and headings are laid out as a table", page.locator(body).evaluate(
                            "b => { const t = b.closest('table'); return [t, t.tHead, b.rows[0], b.rows[0].cells[0]].map(e => getComputedStyle(e).display); }"),
                           ["table", "table-header-group", "table-row", "table-cell"])
                        check(f"{page_id}: the table fits its box", page.locator(body).evaluate(
                            "b => { const box = b.closest('.tablescroll') || b.closest('section'); return box.scrollWidth <= box.clientWidth; }"))
                    pctx.close()

            for width, height in ((320, 720), (390, 844), (1440, 900)):
                with section(f"signage: a screen saved without a name says so beside the field at {width}x{height} (#1207)"):
                    pctx, page, seen = panel(boss, "signage", width, height)
                    page.get_by_role("button", name="Edit Lobby TV 5", exact=True).click()
                    page.select_option("#sgScreenPlaylist", label="Lobby loop")
                    page.select_option("#sgScreenRotation", "90")
                    page.fill("#sgScreenName", "")
                    page.click("#sgScreenSave")
                    said = page.locator("#sgScreenName-error")
                    said.wait_for(state="visible")
                    eq("the message is announced", said.get_attribute("role"), "alert")
                    eq("the field is invalid and described by it", (page.get_attribute("#sgScreenName", "aria-invalid"),
                       page.get_attribute("#sgScreenName", "aria-describedby")), ("true", "sgScreenName-error"))
                    eq("the field has the focus", page.evaluate("document.activeElement.id"), "sgScreenName")
                    check("the field and the message are on the screen, clear of the top bar", page.evaluate(
                        "() => ['sgScreenName', 'sgScreenName-error'].every(id => { const e = document.getElementById(id), r = e.getBoundingClientRect(); "
                        "return r.top >= 0 && r.bottom <= innerHeight && e.contains(document.elementFromPoint(r.left + 5, (r.top + r.bottom) / 2)); })"))
                    eq("the rest of the draft is kept", (page.locator("#sgScreenPlaylist option:checked").inner_text(),
                       page.input_value("#sgScreenRotation"), page.input_value("#sgScreenSlug")), ("Lobby loop", "90", "lobby-5"))
                    page.keyboard.type("Lobby TV 5")
                    eq("typing clears the message", (said.count(), page.get_attribute("#sgScreenName", "aria-invalid"),
                       page.get_attribute("#sgScreenName", "aria-describedby")), (0, None, None))
                    page.keyboard.press("Enter")
                    page.locator("#sgScreenForm").wait_for(state="hidden")
                    saved = screens()["lobby-5"]
                    eq("the corrected screen is saved with the draft", (saved["name"], saved["playlist_id"], saved["rotation"], len(screens())),
                       ("Lobby TV 5", loop["id"], 90, 5))
                    boss.put(f"/api/admin/signage/screens/{saved['id']}", json={"name": "Lobby TV 5", "slug": "lobby-5", "playlist_id": None, "rotation": 0})
                    eq("no script error on the page", seen["errors"], [])
                    pctx.close()

            with section("signage: the help under a child page names its own module (#1210)"):
                pctx, page, seen = panel(boss, "signage/signageweb", 390, 844)
                page.locator("#swList .lrow").first.wait_for(state="visible")
                shown = page.locator("#page-signage a:visible").filter(has_text="Modules page")
                eq("each way to switch a module off says which", shown.all_inner_texts(),
                   ["Switch Web & YouTube off on the Modules page", "Switch it off on the Modules page"])
                guides = page.locator("#page-signage a:visible").filter(has_text="etup guide")
                eq("each guide is named", guides.all_inner_texts(), ["Web & YouTube setup guide", "Setup guide"])
                goes = [g.partition("#")[2] for g in guides.evaluate_all("as => as.map(a => a.href)")]
                eq("and leads to its own part of the readme", goes, ["signage-web-pages-and-youtube", "signage"])
                page.get_by_role("link", name="Switch Web & YouTube off on the Modules page", exact=True).click()
                page.locator("#page-modules").wait_for(state="visible")
                pctx.close()

            boss.post("/api/admin/automation/rehearsal", json={"on": True})
            helper = lobby.user("admin")
            for width in (320, 390, 1440):
                with section(f"Command Center at {width}px: what it says without a key and with one (#1210)"):
                    for who, client in (("owner", boss), ("admin", helper)):
                        pctx, page, seen = panel(client, "commandcenter", width, 844)
                        page.locator("#ccModel:has-text('needs a Vercel AI Gateway key')").wait_for(state="visible")
                        check(f"{who}: nothing to type in or send without a key", not page.locator("#ccSay, #ccSend, #ccNew, #ccForget").locator("visible=true").count())
                        eq(f"{who}: a link only where it can be used", page.locator("#ccModel a").count(), 1 if who == "owner" else 0)
                        check(f"{who}: the rehearsal line is under the heading, not beside it", page.evaluate(
                            "() => document.getElementById('ccRehearsal').getBoundingClientRect().top >= document.querySelector('#page-commandcenter h2').getBoundingClientRect().bottom"))
                        eq(f"{who}: Chat is said once", page.locator("#page-commandcenter").get_by_text("Chat", exact=True).locator("visible=true").count(), 1)
                        check(f"{who}: nothing scrolls sideways", page.evaluate("document.documentElement.scrollWidth <= innerWidth"))
                        if who == "owner":
                            page.click("#ccModel a")
                            page.locator("#page-credentials").wait_for(state="visible")
                            ready = boss.get("/api/admin/mcp").json()
                            ready["ai"]["ready"] = True      # the server's own answer, but for a key this test must not have
                            page.route("**/api/admin/mcp", lambda route: route.fulfill(json=ready))
                            page.go_back()
                            page.locator("#ccSend").wait_for(state="visible")
                            check("with a key the chat is there", page.locator("#ccSay").is_visible() and page.locator("#ccNew").is_visible()
                                  and not page.locator("#ccModel a").count())
                        eq(f"{who}: no script or console error", (seen["errors"], seen["console"]), ([], []))
                        pctx.close()

        with section("stage timer: every clock fits, the editor has the server's range, a Viewer is told why (#1206)"), \
                Live(config={"security": ROOMY, "modules": {"stage_timer": {"enabled": True}}}) as stage:
            boss = stage.owner()

            def act(action, **body):
                r = boss.post("/api/admin/stage-timer/do/" + action, json=body)
                eq(f"{action} {body} is taken", r.status_code, 200)

            # The text itself is measured, as well as its box: digits that run out of the box would be cropped.
            measure = """() => ['label', 'clock', 'message'].flatMap(id => {
                const el = document.getElementById(id), text = document.createRange();
                text.selectNodeContents(el);
                const t = text.getBoundingClientRect(), b = el.getBoundingClientRect();
                return t.width > 0 && t.left >= 0 && t.right <= innerWidth && b.top >= 0 && b.bottom <= innerHeight ? []
                    : [[id, t.left, t.right, b.top, b.bottom]]; })"""
            sctx = browser.new_context()
            page = sctx.new_page()
            page.goto(stage.viewer_url + "/static/modules/stage_timer/screen.html", wait_until="load")
            for text in ("Wrap up", "Please bring the band back on stage now and hold the last song until the video has finished"):
                act("message", text=text)
                for shows, seconds, over in (("9:59", 599, 0), ("1:00:00", 3600, 0), ("10:00:00", 36000, 0), ("+12:00", 0, 720),
                                             ("+10:00:00", 0, 36000)):
                    act("set", seconds=seconds, label="Sermon")
                    if over:
                        act("add", seconds=-over)
                    page.wait_for_function("t => document.getElementById('clock').textContent === t", arg=shows)
                    for w, h in ((320, 568), (390, 844), (768, 1024), (1024, 768), (1440, 900), (1920, 1080)):
                        page.set_viewport_size({"width": w, "height": h})
                        # the page fits itself again when the browser tells it of the new size, a moment after the change
                        with contextlib.suppress(PlaywrightError):
                            page.wait_for_function(f"w => innerWidth === w && !({measure})().length", arg=w, timeout=5000)
                        eq(f"{shows} and {len(text)} letters fit at {w}", page.evaluate(measure), [])
            sctx.close()

            for role in ("operator", "viewer"):
                client = stage.user(role)
                octx = browser_context(browser, viewport={"width": 1280, "height": 900})
                octx.add_cookies([{"name": c.name, "value": c.value, "url": stage.admin_url} for c in client.cookies.jar])
                page = octx.new_page()
                seen = watch(page)
                page.goto(stage.admin_url + "/admin#stagetimer", wait_until="load")
                # the first reading has been drawn; the note itself is on another of the page's tabs
                page.wait_for_function("() => !document.getElementById('stTimesNote').hidden")
                eq(f"{role}: told that it is read-only", page.is_visible("#stReadOnly"), role == "viewer")
                eq(f"{role}: may set the clock", page.is_enabled("#stSet"), role == "operator")
                check(f"{role}: may copy the display link", page.is_enabled("#stCopy"))
                page.wait_for_function("base => document.getElementById('stScreen').href.startsWith(base)",
                                       arg=boss.get("/api/admin/urls").json()["urls"][0])
                if role == "operator":
                    sets = []
                    page.on("request", lambda r: sets.append(r.post_data_json) if r.url.endswith("/do/set") else None)
                    for wrong in ("601", "", "-1", "600.5"):
                        page.fill("#stMinutes", wrong)
                        page.click("#stSet")
                        eq(f"{wrong!r} minutes: refused beside the field", (page.text_content("#stErr"), page.get_attribute("#stMinutes", "aria-invalid")),
                           ("Enter from 0 to 600 minutes. The clock was not changed.", "true"))
                    eq("nothing was sent for those", sets, [])
                    for right, seconds in (("600", 36000), ("1.5", 90)):
                        page.fill("#stMinutes", right)
                        with page.expect_response(lambda r: r.url.endswith("/do/set")) as answer:
                            page.click("#stSet")
                        eq(f"{right} minutes: taken", (answer.value.status, answer.value.json()["held"]), (200, seconds))
                    page.wait_for_selector("#stErr", state="hidden")
                eq(f"{role}: no script or console error on the page", (seen["errors"], seen["console"]), ([], []))
                octx.close()

        with section("stage timer: the stage can read that Relay is gone, and that a restart cleared the clock (#1234)"), \
                Live(config={"security": ROOMY, "modules": {"stage_timer": {"enabled": True}}}) as stage:
            boss = stage.owner()
            for action, body in (("set", {"seconds": 600, "label": "Sermon"}), ("start", {}),
                                 ("message", {"text": "Please bring the band back on stage now"})):
                eq(f"{action} is taken", boss.post("/api/admin/stage-timer/do/" + action, json=body).status_code, 200)
            sctx = browser.new_context(viewport={"width": 1920, "height": 1080})
            page = sctx.new_page()
            page.goto(stage.viewer_url + "/static/modules/stage_timer/screen.html", wait_until="load")
            page.wait_for_function("() => document.getElementById('message').textContent !== ''")
            seconds = "() => { const [m, s] = document.getElementById('clock').textContent.split(':'); return m * 60 + +s; }"
            colour = "id => getComputedStyle(document.getElementById(id)).color"
            plain = page.evaluate(colour, "clock")
            stage.stop()
            page.wait_for_function("() => document.querySelector('main').dataset.link === 'lost'")
            check("the digits go grey", page.evaluate(colour, "clock") != plain)
            left = page.evaluate(seconds)
            page.wait_for_function(f"left => ({seconds})() < left", arg=left)
            check("and are still counted", 500 < page.evaluate(seconds) < left)
            check("the message is still there", page.is_visible("#message"))
            for w, h in ((320, 568), (1024, 768), (1920, 1080)):
                page.set_viewport_size({"width": w, "height": h})
                page.wait_for_function("""w => innerWidth === w && ['label', 'clock', 'message', 'link'].every(id => {
                    const b = document.getElementById(id).getBoundingClientRect();
                    return b.width > 0 && b.left >= 0 && b.right <= innerWidth && b.top >= 0 && b.bottom <= innerHeight; })""", arg=w)
            tall = page.evaluate("parseFloat(getComputedStyle(document.getElementById('link')).fontSize) / innerHeight")
            check(f"the warning is large enough for a room ({tall:.3f} of the height)", tall > 0.04)
            stage._run_server("restart")
            page.wait_for_function("() => document.querySelector('main').dataset.link === 'cleared'")
            eq("the cleared clock says why", (page.text_content("#clock"), page.text_content("#link"), page.is_visible("#message")),
               ("0:00", "Relay restarted and cleared the clock.", False))
            sctx.close()

        with section("the stage view: LIVE only for a slide Relay has just said is up (#1209)"), \
                Live(config={"security": ROOMY, "modules": {"propresenter": {"enabled": True}},
                             "propresenter": {"enabled": True, "view": {"public": True},
                                              "computers": [{"id": "p1", "name": "Main", "host": "127.0.0.1", "port": 1}]}}) as booth:
            sctx = browser.new_context(viewport={"width": 390, "height": 844})
            page = sctx.new_page()
            errors = []
            page.on("pageerror", lambda e: errors.append(str(e)))
            page.goto(booth.viewer_url + "/stage", wait_until="load")

            def says(what, label):
                page.wait_for_function("t => document.querySelector('.sv-state strong').textContent === t", arg=what)
                eq(f"{what or 'live'}: the pane's label and the state shown",
                   (page.text_content(".sv-current .sv-label"), page.is_visible(".sv-state"), page.is_visible(".sv-next")),
                   (label, bool(what), not what))

            says("Waiting for ProPresenter", "Slide")       # the real server, with nothing at that address
            unreachable = booth.viewer().get("/api/stage/live").json()
            up = dict(unreachable, connected=True, live=True, title="Great Song", part="", slide_number=1, slide_count=3,
                      current={"text": "line one", "image": ""}, next={"text": "line two", "image": ""})
            answer = {}
            page.route("**/api/stage/live", lambda route: route.abort() if answer["now"] is None else route.fulfill(
                status=404 if answer["now"] == "off" else 200, json={} if answer["now"] == "off" else answer["now"]))
            for now, what in ((dict(up, live=False), "No slide is up"), (up, ""), (unreachable, "Waiting for ProPresenter"), (up, ""),
                              (None, "Not hearing from Relay"), (up, ""), ("off", "This view is switched off"),
                              (dict(up, configured=False), "ProPresenter is not set up")):
                answer["now"] = now
                says(what, "Slide" if what else "Live")
            eq("no script error on the stage view", errors, [])
            sctx.close()

        # Every other module on, and each of its pages opened by the Owner and by a viewer. The modules the first server
        # runs are left off here: their pages were opened above, and two of them would fight over the same ports.
        already = {"ndi", "intercom", "remote_access", "intercom_remote", "talkback"}
        others = {m: {"enabled": True} for m in MODULES if m not in already}
        with section("every module's pages open with no error"), Live(config={"security": ROOMY, "modules": others}) as full:
            check("the modules were listed", len(others) >= 25, sorted(others))
            listed = {m["id"]: m for m in full.owner().get("/api/admin/modules").json()["modules"]}
            eq("each is on", sorted(m for m in others if not listed.get(m, {}).get("enabled")), [])
            for role in ("owner", "viewer"):
                client = full.owner() if role == "owner" else full.user(role)
                ctx = browser_context(browser, viewport={"width": 1280, "height": 800})
                ctx.add_cookies([{"name": c.name, "value": c.value, "url": full.admin_url} for c in client.cookies.jar])
                page = ctx.new_page()
                seen = watch(page)
                page.goto(full.admin_url + "/admin", wait_until="load")
                names = sorted(set(page.eval_on_selector_all(
                    "nav a[data-page]", "as => as.flatMap(a => (a.dataset.pages || a.dataset.page).split(' '))")) - set(NAV))
                check(f"{role}: module pages are in the menu", bool(names), names)
                for name in names:
                    seen["errors"].clear(); seen["console"].clear(); seen["failed"].clear()
                    page.evaluate("n => { location.hash = n }", name)
                    panel = page.locator(f"#page-{name}")
                    panel.wait_for(state="visible")
                    page.wait_for_timeout(500)      # allow-sleep: shows the page's first reads raise no error
                    check(f"{role} #{name}: the page says something", bool(panel.inner_text().strip()))
                    eq(f"{role} #{name}: no script or console error, no failed request",
                       (seen["errors"], seen["console"], seen["failed"]), ([], [], []))
                ctx.close()

        browser.close()
finally:
    relay.stop()

done()
