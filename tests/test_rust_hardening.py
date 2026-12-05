"""The Rust server's hardening (#691), with this app running behind it, the way the two run together.

Starts `python run.py --upstream-port N` (the app on loopback) and `relay-server` (the sockets) with low limits in
config.json's `security`, then does to the running server what a hostile client would and checks it is refused:

* an oversize body, by `Content-Length` and chunked (no length to check);
* a slow header (a socket that never finishes its request line), which the server drops;
* a `Host` that is not one of Relay's own names (DNS rebinding);
* a cross-site write and a cross-site websocket upgrade (`Origin`);
* a burst of sign-ins past the limit, answered 429 with a wait;
* the same security headers on the viewer port, the panel and a module's own port;
* a lock-out that survives a restart of the server.

Then it opens the panel, the crew pages, the viewer pages and the overlay in a real browser (Playwright, when it is
installed) and requires that no page breaks the Content-Security-Policy it is sent.

The same rules are tested port by port in native/relay-server/tests/hardening.rs. Needs cargo (the server is built here if
it is not already); skipped without it.

Run: .venv/bin/python tests/test_rust_hardening.py
"""
from __future__ import annotations

import http.client
import json
import os
import shutil
import socket
import ssl
import subprocess
import sys
import urllib.parse
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, skip, tmpdir, wait_for  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
NATIVE = ROOT / "native"
TOKEN = "front-token-for-tests"

if shutil.which("cargo") is None:
    skip("cargo is not installed")

build = subprocess.run(["cargo", "build", "--locked", "-p", "relay-server"], cwd=NATIVE, capture_output=True, text=True,
                       timeout=900)  # allow-timeout: a cold build compiles every dependency
if build.returncode != 0:
    print(build.stdout + build.stderr)
    check("relay-server builds", False)
    done()
BINARY = NATIVE / "target" / "debug" / ("relay-server.exe" if os.name == "nt" else "relay-server")


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


VIEWER, ADMIN, SIGNAGE, UPSTREAM = free_port(), free_port(), free_port(), free_port()
HOME = tmpdir("relay-rust-hardening-")
CONFIG = Path(HOME, "config.json")
BODY_CAP = 64 * 1024
CONFIG.write_text(json.dumps({
    "host": "127.0.0.1", "admin_host": "127.0.0.1", "port": VIEWER, "admin_port": ADMIN,
    "modules": {"signage": {"enabled": True}, "crew": {"enabled": True}}, "signage": {"port": SIGNAGE},
    "security": {"body_bytes": BODY_CAP, "header_timeout_s": 2, "body_timeout_s": 2,
                 "rate": {"login": [6, 60]}},
}), encoding="utf-8")
ENV = {**os.environ, "RELAY_HOME": HOME, "RELAY_CONFIG": str(CONFIG), "RELAY_FRONT_TOKEN": TOKEN,
       "RELAY_ANNOUNCE": "0", "RELAY_KEY_STORE": "file", "PYTHONUNBUFFERED": "1"}
ENV.pop("RELAY_DB_BACKUPS", None)
PASSWORD = "correct horse battery"


def trusting_context() -> ssl.SSLContext:
    """TLS that trusts the panel's own certificate and nothing else, as an operator does after checking its fingerprint."""
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.load_verify_locations(cafile=str(Path(HOME, "certs", "admin.crt")))
    return context


def ask(port: int, path: str, *, secure: bool = False, headers: dict | None = None, method: str = "GET", body=None,
        chunked: bool = False):
    """(status, headers lower-cased, body text), or None when nothing answered."""
    try:
        conn = (http.client.HTTPSConnection("127.0.0.1", port, context=trusting_context(), timeout=10) if secure
                else http.client.HTTPConnection("127.0.0.1", port, timeout=10))
        conn.request(method, path, body=body, headers=headers or {}, encode_chunked=chunked)
        resp = conn.getresponse()
        text = resp.read().decode("utf-8", "replace")
        out = resp.status, {k.lower(): v for k, v in resp.getheaders()}, text
        conn.close()
        return out
    except (OSError, http.client.HTTPException):
        return None


def status(reply) -> int:
    return (reply or (0,))[0]


def security(cookie: str):
    reply = ask(ADMIN, "/api/admin/security", secure=True, headers={"Cookie": f"relay_admin={cookie}"})
    return json.loads(reply[2]) if reply and reply[0] == 200 else None


def count(cookie: str, kind: str) -> int:
    data = security(cookie) or {}
    return next((c["count"] for c in data.get("rejections", {}).get("counts", []) if c["kind"] == kind), 0)


app = subprocess.Popen([sys.executable, "run.py", "--upstream-port", str(UPSTREAM)], cwd=ROOT, env=ENV,
                       stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
server = None


def start_server():
    return subprocess.Popen([str(BINARY)], cwd=ROOT, env={**ENV, "RELAY_UPSTREAM": f"http://127.0.0.1:{UPSTREAM}"},
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)


def stop(proc) -> None:
    if proc is not None and proc.poll() is None:
        proc.terminate()
    if proc is not None:
        try:
            proc.wait(timeout=15)  # allow-timeout: a graceful stop flushes the database
        except subprocess.TimeoutExpired:
            proc.kill()


try:
    cookie = ""
    with section("the app and the server start together, with an Owner to ask the Security page"):
        up = wait_for(lambda: ask(UPSTREAM, "/healthz"), timeout=60)  # allow-timeout: the app builds its database on first start
        check("the app answers on its loopback port", bool(up) and up[0] == 200)
        # First run, from this machine, straight to the app: it makes the Owner and signs them in.
        form = urllib.parse.urlencode({"username": "boss", "name": "Boss", "password": PASSWORD, "confirm": PASSWORD})
        made = ask(UPSTREAM, "/admin/setup", method="POST", body=form,
                   headers={"Content-Type": "application/x-www-form-urlencoded"})
        check("the Owner is made", status(made) in (200, 303), made)
        cookie = ((made or (0, {}))[1].get("set-cookie") or "").split("relay_admin=")[-1].split(";")[0]
        check("and signed in", bool(cookie))
        server = start_server()
        ready = wait_for(lambda: ask(VIEWER, "/healthz"), timeout=60)  # allow-timeout: it waits for the app's plan, then mints the certificate
        check("the viewer port answers through the server", bool(ready) and ready[0] == 200)
        data = wait_for(lambda: security(cookie), timeout=30)  # allow-timeout: the panel opens after the plan
        check("the Security page's data is served to the Owner", bool(data))
        names = [p["id"] for p in (data or {}).get("protections", []) if p["on"]]
        eq("every protection is on", sorted(names), sorted(p["id"] for p in (data or {}).get("protections", [])))
        eq("the limits in config.json are the ones in force", (data or {}).get("limits", {}).get("body_bytes"), BODY_CAP)
        eq("and a limit not set is the default", (data or {}).get("limits", {}).get("rate", {}).get("default"), {"count": 1200, "seconds": 60})
        eq("nothing is refused yet", (data or {}).get("rejections", {}).get("total"), 0)

    with section("no page breaks the policy it is sent (panel, crew, viewer, overlay in a real browser)"):
        try:
            from playwright.sync_api import Error as PlaywrightError, sync_playwright
        except ImportError:
            print("  skip Playwright is not installed (pip install playwright, then python -m playwright install chromium-headless-shell)")
            sync_playwright = None
        PANEL_PAGES = ["health", "audio", "audiobus", "targets", "panels", "alerts", "urls", "overlay", "recordings", "schedules",
                       "blocklist", "credentials", "appearance", "aimodels", "users", "audit", "modules", "network", "connections",
                       "helpers", "security"]
        WATCH = ("document.addEventListener('securitypolicyviolation', e => { (window.__csp = window.__csp || [])"
                 ".push(e.violatedDirective + ' blocked ' + (e.blockedURI || 'inline') + ' at ' + e.sourceFile + ':' + e.lineNumber); });")
        if sync_playwright is not None:
            try:
                with sync_playwright() as pw:
                    browser = pw.chromium.launch()
                    # The panel's certificate is its own, minted for this folder; this test talks to a server it started itself.
                    context = browser.new_context(ignore_https_errors=True)
                    context.add_cookies([{"name": "relay_admin", "value": cookie, "url": f"https://127.0.0.1:{ADMIN}"}])
                    context.add_init_script(WATCH)
                    problems: list[str] = []

                    def visit(url: str, hashes: tuple[str, ...] = ()) -> int | None:
                        page = context.new_page()
                        page.on("console", lambda m: problems.append(f"{url}: {m.text}") if "Content Security Policy" in m.text else None)
                        reply = page.goto(url, wait_until="load")
                        page.wait_for_load_state("networkidle")
                        for h in hashes:
                            page.evaluate("h => { location.hash = h; }", h)
                            page.wait_for_load_state("networkidle")
                        problems.extend(f"{url}: {v}" for v in (page.evaluate("window.__csp || []") or []))
                        page.close()
                        return reply.status if reply else None

                    admin = f"https://127.0.0.1:{ADMIN}"
                    viewer = f"http://127.0.0.1:{VIEWER}"
                    eq("the panel loads", visit(f"{admin}/admin", tuple(PANEL_PAGES)), 200)
                    eq("/crew loads", visit(admin + "/crew"), 200)
                    # The join page is on the crew module's own port, where phones are sent.
                    plan = json.loads((ask(UPSTREAM, "/api/internal/front", headers={"X-Relay-Front": TOKEN}) or (0, {}, "{}"))[2])
                    join = next((x["port"] for x in plan.get("listeners", []) if x["key"].startswith("crew")), None)
                    check("the crew module has its own port", join is not None, plan)
                    if join:
                        eq("/crew-join loads", visit(f"http://127.0.0.1:{join}/crew-join"), 200)
                    for path in ("/", "/transcription", "/translation", "/both", "/present", "/status", "/tally", "/overlay"):
                        eq(f"{path} loads", visit(viewer + path), 200)
                    eq("no page broke its Content-Security-Policy", problems, [])
                    # The watch itself works, and an injected script does not run: the policy is doing its job.
                    sec = context.new_page()
                    sec.goto(f"{admin}/admin#security", wait_until="load")
                    sec.wait_for_selector("#secProtections tr td:nth-child(2)")
                    eq("the Security page lists every protection, all on", sec.evaluate(
                        "[...document.querySelectorAll('#secProtections tr td:nth-child(2)')].map(td => td.textContent)"), ["On"] * 8)
                    check("and says nothing has been refused yet", "Nothing has been refused" in sec.inner_text("#secCounts"), sec.inner_text("#secCounts"))
                    sec.close()
                    probe = context.new_page()
                    probe.goto(f"{viewer}/status", wait_until="load")
                    ran = probe.evaluate("() => { const s = document.createElement('script'); s.textContent = 'window.__injected = 1'; "
                                         "document.body.appendChild(s); return window.__injected === 1; }")
                    eq("a script injected into a page does not run", ran, False)
                    check("and the browser reports the refusal", bool(probe.evaluate("window.__csp || []")))
                    probe.close()
                    browser.close()
            except PlaywrightError as exc:
                check("the browser runs", False, str(exc)[:300])

    with section("an oversize body is refused, with a length and without one"):
        big = b"x" * (BODY_CAP + 1)
        eq("by Content-Length", status(ask(VIEWER, "/api/alerts", method="POST", body=big)), 413)
        # No Content-Length: the chunks are counted as they arrive.
        chunks = (b"y" * 16384 for _ in range(8))
        reply = ask(VIEWER, "/api/alerts", method="POST", body=chunks, chunked=True)
        # The server closes while the client is still sending; Windows then resets the connection and the answer is lost with it.
        check("chunked: the body is cut as it arrives", status(reply) == 413 or (os.name == "nt" and status(reply) == 0), status(reply))
        wait_for(lambda: count(cookie, "too_large") >= 2, timeout=10)  # allow-timeout: the count follows the refusal
        check("both are in the refused-request log", count(cookie, "too_large") >= 2, count(cookie, "too_large"))

    with section("a slow header is dropped"):
        with socket.create_connection(("127.0.0.1", VIEWER), timeout=10) as slow:
            slow.sendall(b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Slow: a")
            slow.settimeout(10)
            try:
                gone = slow.recv(1024)
            except OSError:
                gone = b""
            check("the server closes it (no answer to half a request)", gone == b"" or gone.startswith(b"HTTP/1.1 408"), gone[:40])
        wait_for(lambda: count(cookie, "slow_header") >= 1, timeout=10)  # allow-timeout: the count follows the close
        check("and logs it", count(cookie, "slow_header") >= 1)

    with section("a name that is not Relay's is refused (DNS rebinding)"):
        eq("a hostile Host", status(ask(VIEWER, "/healthz", headers={"Host": "evil.example"})), 421)
        eq("on the panel", status(ask(ADMIN, "/healthz", secure=True, headers={"Host": "evil.example:8443"})), 421)
        eq("its own address is served", status(ask(VIEWER, "/healthz")), 200)
        eq("and localhost", status(ask(VIEWER, "/healthz", headers={"Host": f"localhost:{VIEWER}"})), 200)
        check("it is in the log", count(cookie, "bad_host") >= 2, count(cookie, "bad_host"))

    with section("a cross-site write and a cross-site websocket are refused"):
        evil = {"Origin": "https://evil.example"}
        eq("a write", status(ask(VIEWER, "/api/alerts", method="POST", body=b"{}", headers={**evil, "Content-Type": "application/json"})), 403)
        eq("on the panel", status(ask(ADMIN, "/api/admin/me/password", secure=True, method="POST", body=b"{}",
                                      headers={**evil, "Content-Type": "application/json", "Cookie": f"relay_admin={cookie}"})), 403)
        upgrade = {"Upgrade": "websocket", "Connection": "Upgrade", "Sec-WebSocket-Version": "13",
                   "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ=="}
        eq("a websocket upgrade", status(ask(VIEWER, "/ws/helper", headers={**evil, **upgrade})), 403)
        check("a page's own origin is not refused", status(ask(VIEWER, "/api/alerts", method="POST", body=b"{}",
              headers={"Origin": f"http://127.0.0.1:{VIEWER}", "Content-Type": "application/json"})) != 403)
        check("they are in the log", count(cookie, "bad_origin") >= 3, count(cookie, "bad_origin"))

    def sign_in(password: str):
        return ask(ADMIN, "/admin/login", secure=True, method="POST",
                   body=urllib.parse.urlencode({"username": "boss", "password": password}),
                   headers={"Content-Type": "application/x-www-form-urlencoded"})

    with section("a burst of sign-ins is stopped"):
        tries = [status(sign_in("wrong")) for _ in range(6)]
        eq("five wrong tries are answered, then the address is locked out", tries, [401, 401, 401, 401, 401, 429])
        limited = sign_in("wrong")
        eq("a seventh is past the rate limit", status(limited), 429)
        check("with a wait to try again after", bool(limited) and int(limited[1].get("retry-after", "0")) >= 1, limited and limited[1])
        check("and the rate limit is logged", count(cookie, "rate_limited") >= 1, count(cookie, "rate_limited"))
        check("so is the lock-out", count(cookie, "lockout") >= 1, count(cookie, "lockout"))

    with section("the same headers on every port"):
        for label, port, secure, path in (("viewer", VIEWER, False, "/healthz"), ("panel", ADMIN, True, "/healthz"),
                                          ("signage", SIGNAGE, False, "/signage/nothing"), ("a refusal", VIEWER, False, "/admin")):
            reply = ask(port, path, secure=secure)
            seen = (reply or (0, {}))[1]
            eq(f"{label}: nosniff", seen.get("x-content-type-options"), "nosniff")
            eq(f"{label}: referrer policy", seen.get("referrer-policy"), "no-referrer")
            eq(f"{label}: frame rule", seen.get("x-frame-options"), "SAMEORIGIN")
            check(f"{label}: permissions policy", "microphone=" in (seen.get("permissions-policy") or ""))
        page = ask(VIEWER, "/transcription")
        policy = (page or (0, {}))[1].get("content-security-policy", "")
        check("a page carries a policy that does not allow inline script wholesale", "script-src 'self'" in policy and "script-src 'self' 'unsafe-inline'" not in policy, policy)
        check("and names the hash of its own inline script", "'sha256-" in policy, policy)

    with section("a lock-out survives a restart of the server"):
        check("the lock-outs are on disk", Path(HOME, "lockouts.json").exists())
        stop(server)
        server = start_server()
        wait_for(lambda: ask(VIEWER, "/healthz"), timeout=60)  # allow-timeout: it waits for the app's plan
        wait_for(lambda: security(cookie), timeout=30)  # allow-timeout: the panel opens after the plan
        again = sign_in(PASSWORD)
        eq("even the right password is refused after the restart", status(again), 429)
        check("with the lock-out's own sentence", "Too many attempts" in (again or (0, {}, ""))[2], again and again[2][:200])
        locked = [k for k in (security(cookie) or {}).get("lockouts", []) if k["kind"] == "address"]
        check("and the Security page lists it", bool(locked), locked)
finally:
    stop(server)
    stop(app)

done()
