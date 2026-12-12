"""A camera that is not there: RTSP (interleaved H.264) and just enough ONVIF, on loopback, for tests and for trying the Cameras page.

It loops native/modules/cameras/tests/clip.h264 (2 s of ffmpeg's testsrc at 15 pictures a second). No ffmpeg needed.

Run by hand: .venv/bin/python tests/_fake_camera.py    then add the printed addresses on the Cameras page.
"""
from __future__ import annotations

import base64
import socket
import struct
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

CLIP = Path(__file__).resolve().parent.parent / "native/modules/cameras/tests/clip.h264"
FPS = 15


def nals() -> list[bytes]:
    data = CLIP.read_bytes()
    return [part.rstrip(b"\x00") for part in data.split(b"\x00\x00\x01")[1:]]


def payloads(nal: bytes) -> list[bytes]:
    """One NAL as RTP payloads: whole, or in FU-A pieces."""
    if len(nal) <= 1200:
        return [nal]
    head, body = nal[0], nal[1:]
    chunks = [body[i:i + 1200] for i in range(0, len(body), 1200)]
    return [bytes([(head & 0xE0) | 28, (head & 0x1F) | (0x80 if i == 0 else 0) | (0x40 if i == len(chunks) - 1 else 0)]) + c
            for i, c in enumerate(chunks)]


class FakeCamera:
    def __init__(self):
        self.units = nals()
        self.closing = threading.Event()
        self.rtsp = socket.create_server(("127.0.0.1", 0))
        self.url = f"rtsp://127.0.0.1:{self.rtsp.getsockname()[1]}/stream"
        camera = self

        class Onvif(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_POST(self):
                asked = self.rfile.read(int(self.headers.get("Content-Length", 0))).decode()
                if "GetCapabilities" in asked:
                    body = f"<tt:Media><tt:XAddr>{camera.onvif}</tt:XAddr></tt:Media>"
                elif "GetProfiles" in asked:
                    body = '<trt:Profiles token="main" fixed="true"/>'
                else:
                    body = f"<tt:Uri>{camera.url}</tt:Uri>"
                reply = f"<s:Envelope><s:Body>{body}</s:Body></s:Envelope>".encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/soap+xml")
                self.send_header("Content-Length", str(len(reply)))
                self.end_headers()
                self.wfile.write(reply)

        self.http = ThreadingHTTPServer(("127.0.0.1", 0), Onvif)
        self.onvif = f"http://127.0.0.1:{self.http.server_address[1]}/onvif/device_service"

    def __enter__(self):
        threading.Thread(target=self.http.serve_forever, daemon=True).start()
        threading.Thread(target=self._accept, daemon=True).start()
        return self

    def __exit__(self, *exc):
        self.closing.set()
        self.rtsp.close()
        self.http.shutdown()

    def _accept(self):
        while not self.closing.is_set():
            try:
                client, _ = self.rtsp.accept()
            except OSError:
                return
            threading.Thread(target=self._serve, args=(client,), daemon=True).start()

    def _serve(self, client: socket.socket):
        sps = next(n for n in self.units if n[0] & 0x1F == 7)
        pps = next(n for n in self.units if n[0] & 0x1F == 8)
        sdp = ("v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=fake\r\nt=0 0\r\nm=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\n"
               f"a=fmtp:96 packetization-mode=1;sprop-parameter-sets={base64.b64encode(sps).decode()},{base64.b64encode(pps).decode()}\r\n"
               "a=control:trackID=0\r\n")
        with client:
            try:
                asked = b""
                while True:
                    got = client.recv(1024)
                    if not got:
                        return
                    asked += got
                    if b"\r\n\r\n" not in asked:
                        continue
                    lines = asked.decode().split("\r\n")
                    asked = b""
                    method = lines[0].split(" ")[0]
                    cseq = next(line.split(":")[1].strip() for line in lines if line.startswith("CSeq:"))
                    extra, body = "", ""
                    if method == "DESCRIBE":
                        extra, body = f"Content-Type: application/sdp\r\nContent-Base: {self.url}/\r\n", sdp
                    elif method == "SETUP":
                        extra = "Transport: RTP/AVP/TCP;unicast;interleaved=0-1\r\nSession: 1\r\n"
                    elif method == "PLAY":
                        extra = f"Session: 1\r\nRTP-Info: url={self.url}/trackID=0;seq=0;rtptime=0\r\n"
                    client.sendall(f"RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\n{extra}Content-Length: {len(body)}\r\n\r\n{body}".encode())
                    if method == "PLAY":
                        break
                self._play(client)
            except OSError:
                return

    def _play(self, client: socket.socket):
        seq, time = 0, 0
        while not self.closing.is_set():
            for nal in self.units:
                picture = nal[0] & 0x1F in (1, 5)
                parts = payloads(nal)
                for i, part in enumerate(parts):
                    marker = 0x80 if picture and i == len(parts) - 1 else 0
                    packet = struct.pack(">BBHII", 0x80, 0x60 | marker, seq & 0xFFFF, time, 7) + part
                    client.sendall(b"$\x00" + struct.pack(">H", len(packet)) + packet)
                    seq += 1
                if picture:
                    time += 90000 // FPS
                    if self.closing.wait(1 / FPS):
                        return


if __name__ == "__main__":
    with FakeCamera() as fake:
        print(f"RTSP address:  {fake.url}\nONVIF address: {fake.onvif}\nCtrl-C to stop.", flush=True)
        try:
            fake.closing.wait()
        except KeyboardInterrupt:
            pass
