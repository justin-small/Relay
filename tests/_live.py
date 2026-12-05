"""A running Relay for a test to drive over HTTP: the replacement for FastAPI's `TestClient` (#663).

`TestClient(app)` calls the Python app in process, so it can only test the Python server. `Live` starts the programs a
user runs, the app (`run.py --upstream-port`, on loopback) and the Rust server (`relay-server`, which owns the sockets
and serves what it has ported), on throwaway ports in a throwaway home, and hands out `httpx` clients that go through
the real sockets and TLS. A test written against `Live` is a black-box HTTP test: it keeps passing whichever side of the
line a route is on, so the same assertions check a route before and after it is ported, and it still runs when the
Python server is removed (#665; then `Live` stops starting the app).

    from _live import Live, skip_without_server

    skip_without_server()
    with Live(config={"modules": {"crew": {"enabled": True}}}) as relay:
        owner = relay.owner()                    # signed in on the operator panel (https, the panel's own certificate)
        eq("me", owner.get("/api/admin/me").json()["role"], "owner")
        relay.viewer().get("/healthz")           # the plain viewer port
        relay.anonymous().get("/api/admin/me")   # the operator panel, signed out

Clients take a path and keep their cookies, like `TestClient`'s. `owner(role=...)` makes the account first (through the
app's own database, before the servers start), so a test can have an Owner, an Operator and a Viewer.
Needs cargo (the server is built if it is not already; CI builds it first). `skip_without_server()` ends the script as
skipped without it.
"""
from __future__ import annotations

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
from _harness import tmpdir, wait_for  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
NATIVE = ROOT / "native"
FRONT_TOKEN = "live-harness-front-token"
PASSWORD = "correct horse battery"
TEMPORARY = "temporary pass 2468"
BINARY = NATIVE / "target" / "debug" / ("relay-server.exe" if os.name == "nt" else "relay-server")


def skip_without_server() -> None:
    """End the script as skipped when there is no Rust toolchain to build the server with."""
    from _harness import skip
    if not BINARY.exists() and shutil.which("cargo") is None:
        skip("cargo is not installed")


def build_server() -> Path:
    """The path of `relay-server`, built now if it is not there (cargo is a no-op when it is current)."""
    if shutil.which("cargo") is None:
        if BINARY.exists():
            return BINARY
        raise RuntimeError("cargo is not installed and relay-server is not built")
    done = subprocess.run(["cargo", "build", "--locked", "-p", "relay-server"], cwd=NATIVE, capture_output=True, text=True,
                          timeout=900)  # allow-timeout: a cold build compiles every dependency
    if done.returncode != 0:
        raise RuntimeError("relay-server does not build:\n" + done.stdout + done.stderr)
    return BINARY


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Live:
    """The app and the Rust server on free ports, with a config of the test's own; `with` starts and stops them."""

    def __init__(self, config: dict | None = None, env: dict | None = None, app: bool = True):
        """`app=False` runs the Rust server alone, as it will run once the Python server is gone (#665): what it has not
        ported answers 404. The app is started once first, only to lay down the database and config."""
        self.home = tmpdir("relay-live-")
        self.alone = not app
        self.viewer_port, self.admin_port, self.upstream_port = free_port(), free_port(), free_port()
        self.config = {"host": "127.0.0.1", "admin_host": "127.0.0.1", "port": self.viewer_port,
                       "admin_port": self.admin_port, **(config or {})}
        # Every module's own port is a free one too, so two harnesses (or a running Relay) never want the same.
        for key, value in list(self.config.items()):
            if isinstance(value, dict) and value.get("port") == 0:
                self.config[key] = {**value, "port": free_port()}
        # A test signs in many times from one address; the sign-in rate limit (#691) is for a hostile client, not for it.
        self.config.setdefault("security", {}).setdefault("rate", {}).setdefault("login", [1000, 60])
        self.config_path = Path(self.home, "config.json")
        self.env = {**os.environ, "RELAY_HOME": self.home, "RELAY_CONFIG": str(self.config_path),
                    "RELAY_FRONT_TOKEN": FRONT_TOKEN, "RELAY_ANNOUNCE": "0", "RELAY_KEY_STORE": "file",
                    "PYTHONUNBUFFERED": "1", **(env or {})}
        self.env.pop("RELAY_DB_BACKUPS", None)
        self.app: subprocess.Popen | None = None
        self.server: subprocess.Popen | None = None
        self._clients: list = []
        self._made: set[str] = set()
        self.owner_name = "owner"

    # -- life cycle -------------------------------------------------------------------------------------------------
    def __enter__(self) -> "Live":
        self.start()
        return self

    def __exit__(self, *exc) -> None:
        self.stop()

    def start(self) -> None:
        binary = build_server()
        self.config_path.write_text(json.dumps(self.config), encoding="utf-8")
        self.start_app()
        if self.alone:
            self._end(self.app)
            self.app = None
        self._run_server(binary, "start")

    def start_app(self) -> None:
        self.app = subprocess.Popen([sys.executable, "run.py", "--upstream-port", str(self.upstream_port)], cwd=ROOT,
                                    env=self.env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        if not wait_for(lambda: self._upstream("/healthz")[0] == 200, timeout=60):  # allow-timeout: the app builds its database on first start
            raise RuntimeError("the app did not start:\n" + self.output(self.app))

    def _run_server(self, binary: Path, did: str) -> None:
        env = dict(self.env)
        if self.alone:
            env.pop("RELAY_FRONT_TOKEN")
            env.pop("RELAY_UPSTREAM", None)
        else:
            env["RELAY_UPSTREAM"] = f"http://127.0.0.1:{self.upstream_port}"
        # To a file, not a pipe: a test of many requests would fill a pipe nobody reads, and the server would stop writing.
        self.log = Path(self.home, "server.log")
        with self.log.open("ab") as out:
            self.server = subprocess.Popen([str(binary)], cwd=ROOT, env=env, stdout=out, stderr=subprocess.STDOUT)
        if not wait_for(lambda: self._viewer_up(), timeout=60):  # allow-timeout: it waits for the app's plan, then mints the certificate
            self._end(self.server)
            raise RuntimeError(f"relay-server did not {did}:\n" + self.log.read_text(encoding="utf-8", errors="replace")[-4000:])

    def stop(self) -> None:
        for c in self._clients:
            try:
                c.close()
            except Exception:  # noqa: BLE001 - closing a client of a server that is already gone
                pass
        self._clients.clear()
        for proc in (self.server, self.app):
            self._end(proc)
        self.server = self.app = None

    @staticmethod
    def _end(proc: subprocess.Popen | None) -> None:
        if proc is None:
            return
        if proc.poll() is None:
            proc.terminate()
        try:
            proc.wait(timeout=15)  # allow-timeout: a graceful stop flushes the database
        except subprocess.TimeoutExpired:
            proc.kill()

    @staticmethod
    def output(proc: subprocess.Popen | None) -> str:
        if proc is None:
            return ""
        if proc.poll() is None:
            proc.kill()
        try:
            return (proc.communicate(timeout=5)[0] or "")[-4000:]  # allow-timeout: the process was just killed
        except Exception:  # noqa: BLE001
            return ""

    def restart_server(self) -> None:
        """Stop and start only the Rust server (the app keeps running): what a restart does to a lock-out or a session."""
        self._end(self.server)
        self._run_server(BINARY, "restart")

    # -- addresses --------------------------------------------------------------------------------------------------
    @property
    def viewer_url(self) -> str:
        return f"http://127.0.0.1:{self.viewer_port}"

    @property
    def admin_url(self) -> str:
        return f"https://127.0.0.1:{self.admin_port}"

    def listener_port(self, key_prefix: str) -> int | None:
        """The port of a module's own listener (for example "crew", "signage"), from the plan the app gives the server."""
        status, _, body = self._upstream("/api/internal/front")
        if status != 200:
            return None
        return next((x["port"] for x in json.loads(body).get("listeners", []) if x["key"].startswith(key_prefix)), None)

    def module_url(self, key_prefix: str) -> str:
        port = self.listener_port(key_prefix)
        if port is None:
            raise RuntimeError(f"no listener starting with {key_prefix!r}")
        return f"http://127.0.0.1:{port}"

    # -- clients ----------------------------------------------------------------------------------------------------
    def _ssl(self) -> ssl.SSLContext:
        """TLS that trusts the panel's own certificate and nothing else, as an operator does after checking its fingerprint."""
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        context.minimum_version = ssl.TLSVersion.TLSv1_2
        context.load_verify_locations(cafile=str(Path(self.home, "certs", "admin.crt")))
        return context

    def client(self, url: str | None = None, **kwargs):
        """An httpx client for `url` (the operator panel by default). Redirects are not followed unless asked for."""
        import httpx2 as httpx        # what CI installs (starlette's TestClient uses it too)
        url = url or self.admin_url
        kwargs.setdefault("follow_redirects", False)
        kwargs.setdefault("timeout", 10)
        if url.startswith("https"):
            kwargs.setdefault("verify", self._ssl())
        c = httpx.Client(base_url=url, **kwargs)
        self._clients.append(c)
        return c

    def anonymous(self, **kwargs):
        """The operator panel, signed out."""
        return self.client(self.admin_url, **kwargs)

    def viewer(self, **kwargs):
        """The plain viewer port, where a TV or a phone reads."""
        return self.client(self.viewer_url, **kwargs)

    def owner(self, **kwargs):
        """The operator panel, signed in as the Owner (made on first use)."""
        return self.user("owner", username=self.owner_name, **kwargs)

    def user(self, role: str = "owner", username: str | None = None, **kwargs):
        """The operator panel, signed in as an account of `role`, made first if there is none (the first is the Owner).

        Accounts other than the Owner are made through the Owner's own API (`POST /api/admin/users`), as an operator would."""
        username = username or role
        if not self._owner_made():
            form = urllib.parse.urlencode({"username": "owner", "name": "Owner", "password": PASSWORD, "confirm": PASSWORD})
            urlencoded = {"Content-Type": "application/x-www-form-urlencoded"}
            if self.alone:      # no app behind the server: its own first-run form, on the panel
                reply = self.client(self.admin_url).post("/admin/setup", content=form, headers=urlencoded)
                made = (reply.status_code,)
            else:
                made = self._upstream("/admin/setup", method="POST", body=form, headers=urlencoded)
            if made[0] not in (200, 303):
                raise RuntimeError(f"the Owner could not be made: {made[0]}")
            self._owner_ready = True
        if username != self.owner_name and username not in self._made:
            boss = self._sign_in(self.owner_name)
            made = boss.post("/api/admin/users", json={"username": username, "name": username.title(), "role": role,
                                                       "password": TEMPORARY})
            if made.status_code != 200:
                raise RuntimeError(f"account {username} could not be made: {made.status_code} {made.text}")
            # A new account has a temporary password it must change; do that once so the account signs in normally.
            fresh = self._sign_in(username, password=TEMPORARY)
            changed = fresh.post("/api/admin/me/password", json={"current": TEMPORARY, "new": PASSWORD})
            if changed.status_code != 200:
                raise RuntimeError(f"account {username} could not set its password: {changed.status_code} {changed.text}")
            self._made.add(username)
        return self._sign_in(username, **kwargs)

    def _owner_made(self) -> bool:
        return getattr(self, "_owner_ready", False)

    def _sign_in(self, username: str, password: str = PASSWORD, **kwargs):
        c = self.client(self.admin_url, **kwargs)
        reply = c.post("/admin/login", data={"username": username, "password": password})
        if reply.status_code != 303:
            raise RuntimeError(f"sign-in as {username} failed: {reply.status_code} {reply.text[:200]}")
        return c

    # -- the app, straight, for set-up ------------------------------------------------------------------------------
    def _upstream(self, path: str, method: str = "GET", body=None, headers: dict | None = None):
        import http.client
        try:
            conn = http.client.HTTPConnection("127.0.0.1", self.upstream_port, timeout=10)
            conn.request(method, path, body=body, headers={"X-Relay-Front": FRONT_TOKEN, **(headers or {})})
            resp = conn.getresponse()
            out = resp.status, {k.lower(): v for k, v in resp.getheaders()}, resp.read().decode("utf-8", "replace")
            conn.close()
            return out
        except (OSError, http.client.HTTPException):
            return 0, {}, ""

    def _viewer_up(self) -> bool:
        import http.client
        try:
            conn = http.client.HTTPConnection("127.0.0.1", self.viewer_port, timeout=5)
            conn.request("GET", "/healthz")
            ok = conn.getresponse().status == 200
            conn.close()
            return ok and Path(self.home, "certs", "admin.crt").exists()
        except (OSError, http.client.HTTPException):
            return False


class PythonOnly(Live):
    """The Python app by itself, asked on its loopback port as the Rust server asks it: what a ported route is compared
    with (tests/test_parity_live.py). The same clients and accounts as `Live`. It goes with the app (#665)."""

    def start(self) -> None:
        self.config_path.write_text(json.dumps(self.config), encoding="utf-8")
        self.env["RELAY_FRONT_ALONE"] = "1"      # there is no server to stand down for: its modules and sound run here
        self.start_app()

    def client(self, url: str | None = None, **kwargs):
        import httpx2 as httpx
        panel = url is None or url == self.admin_url
        headers = {"X-Relay-Front": FRONT_TOKEN, "X-Relay-Port": str(self.admin_port if panel else self.viewer_port),
                   "X-Forwarded-Proto": "https" if panel else "http", "X-Forwarded-For": "127.0.0.1",
                   **kwargs.pop("headers", {})}
        kwargs.setdefault("follow_redirects", False)
        kwargs.setdefault("timeout", 10)
        c = httpx.Client(base_url=f"http://127.0.0.1:{self.upstream_port}", headers=headers, **kwargs)
        self._clients.append(c)
        return c

    def _sign_in(self, username: str, password: str = PASSWORD, **kwargs):
        c = self.client(**kwargs)
        reply = c.post("/admin/login", data={"username": username, "password": password})
        if reply.status_code != 303:
            raise RuntimeError(f"sign-in as {username} failed: {reply.status_code} {reply.text[:200]}")
        # The session cookie is Secure and this leg is plain http, so it is sent by hand.
        c.headers["Cookie"] = "; ".join(h.split(";", 1)[0] for h in reply.headers.get_list("set-cookie"))
        return c

    def restart_server(self) -> None:
        raise RuntimeError("there is no Rust server here")
