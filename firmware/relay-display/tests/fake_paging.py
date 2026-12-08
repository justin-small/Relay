"""A stand-in for the parent paging module's panel routes (native/modules/parent_paging/src/panels.rs), over TLS with a
certificate of its own, as Relay's is. Standard library only, but for `openssl`, which makes the certificate."""

from __future__ import annotations

import hashlib
import json
import ssl
import subprocess
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


class FakePaging:
    def __init__(self, *, port: int = 0) -> None:
        self.requests: list[tuple[str, dict]] = []
        self.state: dict = {"state": "pair"}
        folder = Path(tempfile.mkdtemp(prefix="fake-paging-"))
        cert, key = folder / "cert.pem", folder / "key.pem"
        subprocess.run(
            ["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes",
             "-days", "1", "-subj", "/CN=relay.local", "-keyout", str(key), "-out", str(cert)],
            check=True, capture_output=True)
        self.fingerprint = hashlib.sha256(ssl.PEM_cert_to_DER_cert(cert.read_text())).hexdigest()
        paging = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *_: object) -> None:
                pass

            def do_POST(self) -> None:  # noqa: N802 - the stdlib's name
                size = int(self.headers.get("Content-Length") or 0)
                body = json.loads(self.rfile.read(size) or b"{}")
                what = self.path.rsplit("/", 1)[1]
                paging.requests.append((what, body))
                raw = json.dumps(paging.state if what == "state" else {"ok": True}).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(raw)
                self.close_connection = True

        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        self._server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
        self._server.daemon_threads = True
        self._server.socket = context.wrap_socket(self._server.socket, server_side=True)
        threading.Thread(target=self._server.serve_forever, daemon=True).start()

    @property
    def port(self) -> int:
        return int(self._server.server_address[1])

    def code(self, key: str) -> str:
        """`panels::pairing_code`: what the admin page shows for this certificate and key."""
        full = hashlib.sha256(f"{self.fingerprint}:{key}".encode()).hexdigest()[:16].upper()
        return " ".join(full[i:i + 4] for i in range(0, 16, 4))

    def close(self) -> None:
        self._server.shutdown()
        self._server.server_close()
