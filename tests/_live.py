"""A running Relay for a test to drive over HTTP (#663).

`Live` starts the program a user runs (`relay-server`) on throwaway ports in a throwaway home, and hands out `httpx`
clients that go through the real sockets and TLS.

    from _live import Live, skip_without_server

    skip_without_server()
    with Live(config={"modules": {"crew": {"enabled": True}}}) as relay:
        owner = relay.owner()                    # signed in on the operator panel (https, the panel's own certificate)
        eq("me", owner.get("/api/admin/me").json()["role"], "owner")
        relay.viewer().get("/healthz")           # the plain viewer port
        relay.anonymous().get("/api/admin/me")   # the operator panel, signed out

Clients take a path and keep their cookies. `user(role=...)` makes the account first, so a test can have an Owner, an
Operator and a Viewer. Needs cargo (the server is built if it is not already; CI builds it first).
`skip_without_server()` ends the script as skipped without it.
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
PASSWORD = "correct horse battery"
TEMPORARY = "temporary pass 2468"
BINARY = NATIVE / "target" / "debug" / ("relay-server.exe" if os.name == "nt" else "relay-server")
# The modules with a port of their own, and the setting that holds it.
LISTENERS = {"crew": "join_port", "signage": "port", "cameras": "share_port"}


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
    """The server on free ports, with a config of the test's own; `with` starts and stops it."""

    def __init__(self, config: dict | None = None, env: dict | None = None):
        self.home = tmpdir("relay-live-")
        self.viewer_port, self.admin_port = free_port(), free_port()
        self.config = {"host": "127.0.0.1", "admin_host": "127.0.0.1", "port": self.viewer_port,
                       "admin_port": self.admin_port, **(config or {})}
        # Every module's own port is a free one too, so two harnesses (or a running Relay) never want the same.
        for module, setting in LISTENERS.items():
            self.config[module] = {setting: free_port(), **self.config.get(module, {})}
        # A test signs in many times from one address; the sign-in rate limit (#691) is for a hostile client, not for it.
        self.config.setdefault("security", {}).setdefault("rate", {}).setdefault("login", [1000, 60])
        self.config_path = Path(self.home, "config.json")
        self.env = {**os.environ, "RELAY_HOME": self.home, "RELAY_CONFIG": str(self.config_path),
                    "RELAY_ANNOUNCE": "0", "RELAY_KEY_STORE": "file", **(env or {})}
        self.env.pop("RELAY_DB_BACKUPS", None)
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
        build_server()
        self.config_path.write_text(json.dumps(self.config), encoding="utf-8")
        self._run_server("start")

    def _run_server(self, did: str) -> None:
        # To a file, not a pipe: a test of many requests would fill a pipe nobody reads, and the server would stop writing.
        self.log = Path(self.home, "server.log")
        with self.log.open("ab") as out:
            self.server = subprocess.Popen([str(BINARY)], cwd=ROOT, env=self.env, stdout=out, stderr=subprocess.STDOUT)
        if not wait_for(lambda: self._viewer_up(), timeout=60):  # allow-timeout: it builds the database and mints the certificate
            self._end(self.server)
            raise RuntimeError(f"relay-server did not {did}:\n" + self.log.read_text(encoding="utf-8", errors="replace")[-4000:])

    def stop(self) -> None:
        for c in self._clients:
            try:
                c.close()
            except Exception:  # noqa: BLE001 - closing a client of a server that is already gone
                pass
        self._clients.clear()
        self._end(self.server)
        self.server = None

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

    def restart_server(self) -> None:
        """Stop and start the server: what a restart does to a lock-out or a session."""
        self._end(self.server)
        self._run_server("restart")

    # -- addresses --------------------------------------------------------------------------------------------------
    @property
    def viewer_url(self) -> str:
        return f"http://127.0.0.1:{self.viewer_port}"

    @property
    def admin_url(self) -> str:
        return f"https://127.0.0.1:{self.admin_port}"

    def listener_port(self, module: str) -> int:
        """The port of a module's own listener ("crew" or "signage")."""
        return self.config[module][LISTENERS[module]]

    def module_url(self, module: str) -> str:
        return f"http://127.0.0.1:{self.listener_port(module)}"

    # -- clients ----------------------------------------------------------------------------------------------------
    def _ssl(self) -> ssl.SSLContext:
        """TLS that trusts the panel's own certificate and nothing else, as an operator does after checking its fingerprint."""
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        context.minimum_version = ssl.TLSVersion.TLSv1_2
        context.load_verify_locations(cafile=str(Path(self.home, "certs", "admin.crt")))
        return context

    def client(self, url: str | None = None, **kwargs):
        """An httpx client for `url` (the operator panel by default). Redirects are not followed unless asked for."""
        import httpx2 as httpx        # what CI installs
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
            made = self.client(self.admin_url).post("/admin/setup", content=form, headers=urlencoded)
            if made.status_code not in (200, 303):
                raise RuntimeError(f"the Owner could not be made: {made.status_code}")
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

    def _viewer_up(self) -> bool:
        import http.client
        try:
            conn = http.client.HTTPConnection("127.0.0.1", self.viewer_port, timeout=5)
            conn.request("GET", "/healthz")
            ok = conn.getresponse().status == 200
            conn.close()
            if not (ok and Path(self.home, "certs", "admin.crt").exists()):
                return False
            # The panel's port opens on its own: a slow runner answers on the viewer port before it.
            socket.create_connection(("127.0.0.1", self.admin_port), timeout=5).close()
            return True
        except (OSError, http.client.HTTPException):
            return False
