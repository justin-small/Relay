#!/usr/bin/env python3
"""Stress-test Relay and show where it slows down.

    .venv/bin/python tools/stress.py http     --seconds 20 --steps 10,50,200     # pages and admin API, stepped concurrency
    .venv/bin/python tools/stress.py sse      --viewers 50,200,500               # caption viewers held open (rehearsal captions)
    .venv/bin/python tools/stress.py alerts   --listeners 100 --rate 20          # stage messages out to many pages
    .venv/bin/python tools/stress.py modules  --cycles 15                        # switch modules on and off under load
    .venv/bin/python tools/stress.py talkback --viewers 50,200,500               # talkback readers on eight lanes
    .venv/bin/python tools/stress.py all      --quick                            # everything, short

Each scenario starts its own relay-server on ports 18080 / 18443 with a throwaway config and database, in rehearsal mode
(RELAY_DEMO=1: canned captions, no OpenAI), so nothing real is touched. Build it first:

    cargo build --release -p relay-server -p relay-ndi --example stress_camera --bin relay-server --manifest-path native/Cargo.toml

While a scenario runs, a canary asks `/api/targets` ten times a second: if the canary's latency jumps, something the load
reached held up the server. The server's memory, CPU and thread count are sampled every two seconds, so a leak shows as a
slope. Compare runs on the same machine. It needs `pip install httpx2`.

Results print as tables and are written as JSON to `--out` (default stress-results/).

Not covered on purpose: the remote intercom (it needs a Cloudflare tunnel). Not part of the test suite (no `test_` prefix).
"""
from __future__ import annotations

import argparse
import asyncio
import contextlib
import json
import multiprocessing
import os
import random
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import httpx2 as httpx

REPO = Path(__file__).resolve().parent.parent
PORT, ADMIN_PORT = 18080, 18443
# RELAY_STRESS_VIEWER / RELAY_STRESS_ADMIN point the load at something in front of Relay (the axum front door, #651)
# instead of at Relay itself; Relay is still started on PORT / ADMIN_PORT, and its memory and CPU are still what is sampled.
VIEWER = os.environ.get("RELAY_STRESS_VIEWER", f"http://127.0.0.1:{PORT}")
ADMIN = os.environ.get("RELAY_STRESS_ADMIN", f"https://127.0.0.1:{ADMIN_PORT}")
PASSWORD = "stress-test-password-1"
RELEASE = REPO / "native" / "target" / "release"
SERVER = RELEASE / ("relay-server.exe" if os.name == "nt" else "relay-server")
SENDER = RELEASE / "examples" / ("stress_camera.exe" if os.name == "nt" else "stress_camera")
PRE_ENABLED: list[str] = []   # modules switched on in the first config: the server starts only the modules that are on when it starts


# -- numbers ---------------------------------------------------------------------------------------------------
def pct(xs: list[float], p: float) -> float:
    if not xs:
        return 0.0
    xs = sorted(xs)
    return xs[min(len(xs) - 1, int(len(xs) * p / 100))]


def summarize(ms: list[float]) -> dict:
    return {"n": len(ms), "p50": round(pct(ms, 50), 1), "p95": round(pct(ms, 95), 1), "p99": round(pct(ms, 99), 1),
            "max": round(max(ms), 1) if ms else 0.0}


def table(title: str, header: list[str], rows: list[list]) -> None:
    print(f"\n{title}")
    widths = [max(len(str(x)) for x in col) for col in zip(header, *rows)]
    print("  " + "  ".join(h.ljust(w) for h, w in zip(header, widths)))
    for r in rows:
        print("  " + "  ".join(str(x).ljust(w) for x, w in zip(r, widths)))


# -- the server under test -------------------------------------------------------------------------------------
def _ps(pid: int, *fields: str) -> list[str]:
    out = subprocess.run(["ps", "-o", ",".join(f"{f}=" for f in fields), "-p", str(pid)],
                         capture_output=True, text=True).stdout.split()
    return out


def _cpu_seconds(text: str) -> float:
    """`ps` cputime: [[H:]M:]S[.ff]."""
    total = 0.0
    for part in text.split(":"):
        total = total * 60 + float(part)
    return total


def _threads(pid: int) -> int:
    if sys.platform.startswith("linux"):
        with contextlib.suppress(OSError):
            m = re.search(r"Threads:\s+(\d+)", Path(f"/proc/{pid}/status").read_text())
            return int(m.group(1)) if m else 0
    if sys.platform == "darwin":
        return max(0, len(subprocess.run(["ps", "-M", "-p", str(pid)], capture_output=True, text=True).stdout.splitlines()) - 1)
    return 0


def _fds(pid: int) -> int:
    if sys.platform.startswith("linux"):
        with contextlib.suppress(OSError):
            return len(os.listdir(f"/proc/{pid}/fd"))
    with contextlib.suppress(OSError, FileNotFoundError):
        return max(0, len(subprocess.run(["lsof", "-p", str(pid)], capture_output=True, text=True).stdout.splitlines()) - 1)
    return 0


class Sampler(threading.Thread):
    """Memory, CPU, threads and open files of one process, every `every` seconds."""

    def __init__(self, pid: int, every: float = 2.0) -> None:
        super().__init__(daemon=True)
        self.pid, self.every, self.rows = pid, every, []
        self._halt = threading.Event()

    def run(self) -> None:
        last_cpu, last_t = None, None
        while not self._halt.is_set():
            got = _ps(self.pid, "rss", "cputime")
            if len(got) == 2:
                now, cpu = time.time(), _cpu_seconds(got[1])
                pct_cpu = 100 * (cpu - last_cpu) / (now - last_t) if last_cpu is not None and now > last_t else 0.0
                last_cpu, last_t = cpu, now
                self.rows.append({"t": now, "rss_mb": int(got[0]) / 1024, "cpu_pct": pct_cpu,
                                  "threads": _threads(self.pid), "fds": _fds(self.pid)})
            self._halt.wait(self.every)

    def finish(self) -> dict:
        self._halt.set()
        self.join(timeout=5)
        if not self.rows:
            return {}
        first, last = self.rows[0], self.rows[-1]
        minutes = max((last["t"] - first["t"]) / 60, 1e-9)
        return {"rss_start_mb": round(first["rss_mb"], 1), "rss_end_mb": round(last["rss_mb"], 1),
                "rss_peak_mb": round(max(r["rss_mb"] for r in self.rows), 1),
                "rss_growth_mb_per_min": round((last["rss_mb"] - first["rss_mb"]) / minutes, 2),
                "cpu_pct_mean": round(statistics.fmean(r["cpu_pct"] for r in self.rows), 1),
                "cpu_pct_peak": round(max(r["cpu_pct"] for r in self.rows), 1),
                "threads_start": first["threads"], "threads_end": last["threads"],
                "fds_start": first["fds"], "fds_end": last["fds"]}


class Server:
    """Relay on its own ports with a throwaway config and database, in rehearsal mode."""

    def __init__(self) -> None:
        self.dir = Path(tempfile.mkdtemp(prefix="relay-stress-"))
        self.proc: subprocess.Popen | None = None
        self.sampler: Sampler | None = None
        self.cookies: dict[str, str] = {}
        self.log = self.dir / "relay.log"

    def __enter__(self) -> "Server":
        (self.dir / "config.json").write_text(json.dumps({
            "host": "127.0.0.1", "admin_host": "127.0.0.1", "port": PORT, "admin_port": ADMIN_PORT,
            "targets": {"SPANISH": {"enabled": True}},
            "alerts": {"messages": {"free": {"screens": ["stress"]}}},
            **({"modules": {m: {"enabled": True} for m in PRE_ENABLED}} if PRE_ENABLED else {}),
            # The load comes from one address, so the server's own per-address limits (#691) would refuse it: lift them for the test.
            "security": {"rate": {k: [4_000_000, 60] for k in ("default", "login", "token", "pairing", "static", "operator")},
                         "conns_per_peer": 100_000, "conns_total": 100_000}}))
        env = {**os.environ, "RELAY_HOME": str(self.dir), "RELAY_CONFIG": str(self.dir / "config.json"),
               "RELAY_DATABASE": str(self.dir / "relay.db"), "RELAY_CERT_DIR": str(self.dir / "certs"),
               "RELAY_KEY_STORE": "file", "RELAY_DEMO": "1", "RELAY_APP_DIR": str(REPO / "app")}
        log = self.log.open("wb")
        if not SERVER.exists():
            raise SystemExit(f"{SERVER} is missing: build it first (see the top of this file)")
        self.proc = subprocess.Popen([str(SERVER)], cwd=REPO, env=env, stdout=log, stderr=subprocess.STDOUT,
                                     start_new_session=True)  # own process group, so __exit__ can stop children too
        deadline = time.time() + 60
        while time.time() < deadline:
            if self.proc.poll() is not None:
                raise SystemExit(f"Relay exited at start (code {self.proc.returncode}); see {self.log}\n"
                                 + self.log.read_text()[-2000:])
            with contextlib.suppress(httpx.HTTPError):
                if httpx.get(f"{VIEWER}/api/targets", timeout=2).status_code == 200:
                    break
            time.sleep(0.5)
        else:
            raise SystemExit(f"Relay did not answer within 60 s; see {self.log}")
        self._sign_up()
        self.sampler = Sampler(self.proc.pid)
        self.sampler.start()
        return self

    def _sign_up(self) -> None:
        r = httpx.post(f"{ADMIN}/admin/setup", verify=False, follow_redirects=False,  # nosec B501 - the stress test drives its own local Relay, which has a self-signed certificate
                       data={"username": "stress", "name": "Stress", "password": PASSWORD, "confirm": PASSWORD})
        if r.status_code not in (200, 302, 303) or not r.cookies:
            raise SystemExit(f"first-run setup refused ({r.status_code}): {r.text[:300]}")
        self.cookies = dict(r.cookies)

    def admin(self, **kw) -> httpx.AsyncClient:
        return httpx.AsyncClient(base_url=ADMIN, verify=False, cookies=self.cookies, timeout=30, **kw)  # nosec B501 - local Relay, self-signed certificate

    def viewer(self, **kw) -> httpx.AsyncClient:
        return httpx.AsyncClient(base_url=VIEWER, timeout=30,
                                 limits=httpx.Limits(max_connections=2000, max_keepalive_connections=2000), **kw)

    def resources(self) -> dict:
        return self.sampler.finish() if self.sampler else {}

    def __exit__(self, *exc) -> None:
        if self.proc:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(self.proc.pid, 15)
            with contextlib.suppress(subprocess.TimeoutExpired):
                self.proc.wait(timeout=15)
            with contextlib.suppress(ProcessLookupError):
                os.killpg(self.proc.pid, 9)
        tail = self.log.read_text(errors="replace")
        bad = [ln for ln in tail.splitlines() if re.search(r"Traceback|ERROR|CRITICAL|Task exception", ln)]
        if bad:
            print(f"\nserver log has {len(bad)} error line(s); first: {bad[0][:200]}\n  full log: {self.dir / 'relay.log'}")
        else:
            shutil.rmtree(self.dir, ignore_errors=True)


class Canary:
    """Asks a cheap route ten times a second. Its latency is the event loop's lag while the load runs."""

    def __init__(self, server: Server) -> None:
        self.server, self.ms, self.errors, self._task = server, [], 0, None

    async def _run(self) -> None:
        async with self.server.viewer() as c:
            while True:
                t = time.perf_counter()
                try:
                    r = await c.get("/api/targets", timeout=10)
                    if r.status_code != 200:
                        self.errors += 1
                except httpx.HTTPError:
                    self.errors += 1
                self.ms.append((time.perf_counter() - t) * 1000)
                await asyncio.sleep(0.1)

    async def __aenter__(self) -> "Canary":
        self._task = asyncio.create_task(self._run())
        return self

    async def __aexit__(self, *exc) -> None:
        self._task.cancel()
        with contextlib.suppress(asyncio.CancelledError):
            await self._task

    def result(self) -> dict:
        return {**summarize(self.ms), "errors": self.errors}

    def mark(self) -> int:
        return len(self.ms)

    def since(self, mark: int) -> dict:
        return summarize(self.ms[mark:])


# -- the loaded state: NDI cameras, a full audio bus and 32 meters ---------------------------------------------------
SIZES = {"1080": "1920x1080", "720": "1280x720", "480": "854x480"}
LANE_CHANNELS = 6                   # tones each synthetic camera carries; 6 cameras x 6 = 36, the bus takes 32
OUTPUTS, OUT_CHANNELS = 3, 8        # the full matrix feeds three 8-channel NDI sound outputs


class Load:
    """Put Relay into the state of a busy show before a scenario runs on top of it, and say what it did to it.

    * NDI cameras, each its own process (the relay-ndi example `stress_camera`): 4 x 1080p and 2 x 720p by default (`--ndi`), 30 fps,
      six channels of tone each. Relay receives all of them: a viewer stream and a level poll on each, and picture
      analysis on two.
    * The audio bus full: all 32 lanes patched from the cameras' sound, three 8-channel NDI outputs, every lane routed to
      every output channel (768 crosspoints at -40 dB).
    * 32 sound meters, one on each lane.
    """

    def __init__(self, server: Server, streams: str, meters: int = 32) -> None:
        self.server, self.meters = server, meters
        self.spec = [(kind, int(n)) for kind, n in (part.split(":") for part in streams.split(",") if part)]
        self.procs: list[subprocess.Popen] = []
        self.names: list[str] = []
        self.tasks: list[asyncio.Task] = []
        self.before: dict = {}

    async def start(self) -> None:
        if not SENDER.exists():
            raise SystemExit(f"{SENDER} is missing: build it first (see the top of this file)")
        for kind, n in self.spec:
            for i in range(n):
                name = f"STRESS-{kind}-{i + 1}"
                p = subprocess.Popen([str(SENDER), name, SIZES[kind], "--channels", str(LANE_CHANNELS)],
                                     cwd=REPO, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
                self.procs.append(p)
        for p in self.procs:
            line = await asyncio.get_running_loop().run_in_executor(None, p.stdout.readline)
            if line.strip() != "ready":
                raise SystemExit("an NDI test camera did not start: " + (p.stderr.read() if p.poll() is not None else line))
        async with self.server.admin() as c:
            r = await c.post("/api/admin/modules/ndi", json={"enabled": True})
            if r.status_code != 200:
                raise SystemExit(f"cannot switch the NDI module on: {r.status_code} {r.text[:200]}")
            want, deadline = len(self.procs), time.time() + 45
            while time.time() < deadline:
                await c.post("/api/admin/ndi/scan")
                snap = (await c.get("/api/admin/ndi")).json()
                if not snap.get("available"):
                    # The server picks up a module switched on up to five seconds later, so wait for it before saying so.
                    if time.time() < deadline - 20:
                        await asyncio.sleep(2)
                        continue
                    raise SystemExit("the NDI runtime is not available: " + str(snap.get("error")))
                found = sorted(s["name"] for s in snap["sources"] if "STRESS-" in s["name"] and s.get("online", True))
                if len(found) >= want:
                    self.names = found
                    break
                await asyncio.sleep(2)
            else:
                raise SystemExit(f"Relay found {len(found)} of {want} NDI test cameras in 45 s")
            nlanes = min(32, len(self.names) * LANE_CHANNELS)   # fewer than six cameras leave lanes unpatched
            lanes = [{"lane": n + 1, "name": f"cam {n // LANE_CHANNELS + 1} ch {n % LANE_CHANNELS + 1}", "source": "ndi",
                      "device": self.names[n // LANE_CHANNELS], "channel": n % LANE_CHANNELS} for n in range(nlanes)]
            outputs = [{"id": f"o{i + 1}", "name": f"Out {i + 1}", "output": "ndi", "device": f"stress-out-{i + 1}",
                        "channels": OUT_CHANNELS} for i in range(OUTPUTS)]
            matrix = [{"in": lane, "out": o["id"], "ch": ch, "gain_db": -40.0}
                      for o in outputs for ch in range(1, OUT_CHANNELS + 1) for lane in range(1, nlanes + 1)]
            r = await c.post("/api/admin/audiobus", json={"lanes": lanes, "outputs": outputs, "matrix": matrix}, timeout=120)
            if r.status_code != 200:
                raise SystemExit(f"cannot set up the audio bus: {r.status_code} {r.text[:300]}")
            meters = [{"id": f"m{n + 1}", "name": f"Meter {n + 1}", "lane": n + 1, "kind": "room"} for n in range(min(self.meters, nlanes))]
            r = await c.post("/api/admin/metering", json={"meters": meters})
            if r.status_code != 200:
                raise SystemExit(f"cannot set up the meters: {r.status_code} {r.text[:300]}")
            await c.post("/api/admin/ndi/analysis/open", json={"source": self.names[0]})
            await c.post("/api/admin/ndi/analysis/open", json={"source": self.names[-1]})
        self.tasks = [asyncio.create_task(self._watch(n)) for n in self.names]
        await asyncio.sleep(10)                       # settle
        self.before = await self.health()

    async def _watch(self, name: str) -> None:
        """A page's worth of reading one camera: the picture stream held open, and its levels polled."""
        async def level() -> None:
            async with self.server.admin() as c:
                while True:
                    with contextlib.suppress(httpx.HTTPError):
                        await c.get(f"/ndi/level/{name}")
                    await asyncio.sleep(1)
        poll = asyncio.create_task(level())
        try:
            async with self.server.admin() as c:
                async with c.stream("GET", f"/ndi/stream/{name}", timeout=httpx.Timeout(30, read=None)) as r:
                    async for _ in r.aiter_bytes():
                        pass
        except (httpx.HTTPError, asyncio.CancelledError):
            pass
        finally:
            poll.cancel()

    async def health(self) -> dict:
        async with self.server.admin() as c:
            bus = (await c.get("/api/admin/audiobus")).json()["status"]
            mtr = (await c.get("/api/admin/metering")).json()["status"]
            ndi = (await c.get("/api/admin/ndi")).json()
        lanes = bus["lanes"]
        rows = mtr if isinstance(mtr, list) else list(mtr.values()) if isinstance(mtr, dict) else []
        live = [x for x in rows if isinstance(x, dict) and any(isinstance(x.get(k), (int, float)) for k in ("a_fast", "leq_a", "a_slow"))]
        return {"lanes_open": sum(1 for l in lanes if l["state"] in ("open", "ok", "running", "active")),
                "lanes_patched": sum(1 for l in lanes if l["patched"]),
                "lane_states": sorted({l["state"] for l in lanes if l["patched"]}),
                "inputs_dropped": sum(i["dropped"] or 0 for i in bus["inputs"]),
                "output_underruns": sum(o["underruns"] for o in bus["outputs"]),
                "underruns_by_output": {o["id"]: o["underruns"] for o in bus["outputs"]},
                "output_states": sorted({o["state"] for o in bus["outputs"]}),
                "meters_reading": len(live), "meters": len(rows),
                "ndi_fps": sorted({round(s.get("fps") or 0) for s in ndi["sources"] if "STRESS-" in s["name"]})}

    async def stop(self) -> dict:
        after = await self.health()
        for t in self.tasks:
            t.cancel()
        await asyncio.gather(*self.tasks, return_exceptions=True)
        for p in self.procs:
            p.terminate()
        for p in self.procs:
            with contextlib.suppress(subprocess.TimeoutExpired):
                p.wait(timeout=10)
        return after

    def report(self, after: dict) -> dict:
        d = {"cameras": len(self.names), "before": self.before, "after": after}
        keys = ["lanes_open", "lanes_patched", "inputs_dropped", "output_underruns", "meters_reading", "ndi_fps"]
        table("loaded state (audio bus, meters, NDI), before and after the scenario",
              ["", *keys], [["before", *[self.before.get(k) for k in keys]], ["after", *[after.get(k) for k in keys]]])
        print(f"  lane states {after['lane_states']}, output states {after['output_states']}")
        d["underruns_during"] = {i: n - self.before["underruns_by_output"].get(i, 0) for i, n in after["underruns_by_output"].items()}
        print(f"  underruns during the scenario, per output: {d['underruns_during']}")
        return d


async def with_load(server: Server, streams: str | None, scenario) -> dict:
    """Run `scenario` (a coroutine) with the loaded state around it, when `streams` is given."""
    if not streams:
        return await scenario
    load = Load(server, streams)
    try:
        await load.start()
    except BaseException:
        for p in load.procs:          # a camera left running holds its NDI name, so the next run could not make it
            p.terminate()
        raise
    try:
        res = await scenario
    finally:
        after = await load.stop()
    res["load"] = load.report(after)
    return res


# -- scenario: pages and API at rising concurrency ------------------------------------------------------------
VIEWER_ROUTES = ["/", "/translation", "/transcription", "/status", "/api/targets", "/static/relay-ui.js"]
ADMIN_ROUTES = ["/api/admin/state", "/api/admin/status", "/api/admin/audiobus", "/api/admin/metering",
                "/api/admin/modules", "/api/admin/devices", "/api/admin/urls"]


async def _http_workers(cookies: dict, workers: int, stop: float) -> tuple[dict, dict]:
    """One load process's share of the workers. Each worker has its own clients: one shared pool costs more the more
    requests wait on it, which is the load generator slowing down, not Relay (#784)."""
    lat: dict[str, list[float]] = {}
    errs: dict[str, int] = {}
    tls = httpx.create_ssl_context(verify=False)  # nosec B501 - local Relay, self-signed certificate; made once, not per client

    async def worker() -> None:
        async with httpx.AsyncClient(base_url=VIEWER, timeout=30) as viewer, \
                httpx.AsyncClient(base_url=ADMIN, verify=tls, cookies=cookies, timeout=30) as admin:
            while time.time() < stop:
                on_admin = random.random() < 0.4
                path = random.choice(ADMIN_ROUTES if on_admin else VIEWER_ROUTES)
                t = time.perf_counter()
                try:
                    r = await (admin if on_admin else viewer).get(path)
                    ok = r.status_code < 400
                except httpx.HTTPError:
                    ok = False
                lat.setdefault(path, []).append((time.perf_counter() - t) * 1000)
                if not ok:
                    errs[path] = errs.get(path, 0) + 1

    await asyncio.gather(*(worker() for _ in range(workers)))
    return lat, errs


def _http_process(cookies: dict, workers: int, stop: float) -> tuple[dict, dict]:
    return asyncio.run(_http_workers(cookies, workers, stop))


async def scenario_http(server: Server, seconds: float, steps: list[int]) -> dict:
    out: dict = {"steps": []}
    # One Python process tops out near a thousand requests a second, far below the server, so the workers are spread over
    # several. "spawn", because this process has threads.
    procs = max(1, (os.cpu_count() or 2) // 2)
    loop = asyncio.get_running_loop()
    with ProcessPoolExecutor(procs, mp_context=multiprocessing.get_context("spawn")) as pool:
        await asyncio.gather(*(loop.run_in_executor(pool, time.sleep, 0.2) for _ in range(procs)))   # start every process before timing
        async with Canary(server) as canary:
            for workers in steps:
                lat: dict[str, list[float]] = {}
                errs: dict[str, int] = {}
                stop = time.time() + seconds
                mark = canary.mark()
                shares = [workers // procs + (i < workers % procs) for i in range(procs)]
                for got, bad in await asyncio.gather(*(loop.run_in_executor(pool, _http_process, server.cookies, n, stop)
                                                       for n in shares if n)):
                    for path, ms in got.items():
                        lat.setdefault(path, []).extend(ms)
                    for path, n in bad.items():
                        errs[path] = errs.get(path, 0) + n
                total = sum(len(v) for v in lat.values())
                step = {"workers": workers, "rps": round(total / seconds), "errors": sum(errs.values()),
                        "canary": canary.since(mark), "routes": {p: summarize(v) | {"errors": errs.get(p, 0)} for p, v in lat.items()}}
                out["steps"].append(step)
                table(f"http, {workers} workers: {step['rps']} requests/s, {step['errors']} errors, canary p99 {step['canary']['p99']} ms",
                      ["route", "n", "p50", "p95", "p99", "max", "errors"],
                      sorted(([p, s["n"], s["p50"], s["p95"], s["p99"], s["max"], s["errors"]] for p, s in step["routes"].items()),
                             key=lambda r: -r[4])[:8])
            out["canary"] = canary.result()
    return out


# -- scenario: caption viewers held open ------------------------------------------------------------------------
async def _viewer_stream(server: Server, path: str, hold: float, stats: dict, lang: str | None = None) -> None:
    last, gaps, got = None, [], 0
    try:
        async with server.viewer() as c:
            async with c.stream("GET", path, timeout=httpx.Timeout(30, read=None)) as r:
                if r.status_code != 200:
                    stats["refused"] += 1
                    return
                stats["connected"] += 1
                end = time.time() + hold
                async for chunk in r.aiter_bytes():
                    now = time.time()
                    got += chunk.count(b"\n\n")
                    if last is not None:
                        gaps.append(now - last)
                    last = now
                    if now > end:
                        break
    except httpx.HTTPError:
        stats["dropped"] += 1
    stats["events"] += got
    if gaps:
        stats["max_gap_s"] = max(stats["max_gap_s"], max(gaps))


async def scenario_sse(server: Server, seconds: float, ladder: list[int]) -> dict:
    out: dict = {"steps": []}
    async with Canary(server) as canary:
        for viewers in ladder:
            stats = {"connected": 0, "refused": 0, "dropped": 0, "events": 0, "max_gap_s": 0.0}
            mark, t0 = canary.mark(), time.time()
            await asyncio.gather(*(_viewer_stream(server, "/stream?stream=translation&lang=SPANISH", seconds, stats)
                                   for _ in range(viewers)))
            step = {"viewers": viewers, **stats, "events_per_viewer_s": round(stats["events"] / max(stats["connected"], 1) / seconds, 2),
                    "canary": canary.since(mark), "secs": round(time.time() - t0, 1)}
            out["steps"].append(step)
            table(f"sse, {viewers} viewers", ["connected", "refused", "dropped", "events/viewer/s", "longest silence s", "canary p50", "canary p99", "canary max"],
                  [[stats["connected"], stats["refused"], stats["dropped"], step["events_per_viewer_s"],
                    round(stats["max_gap_s"], 1), step["canary"]["p50"], step["canary"]["p99"], step["canary"]["max"]]])
        out["canary"] = canary.result()
    return out


# -- scenario: stage messages to many pages ------------------------------------------------------------------------
async def scenario_alerts(server: Server, seconds: float, listeners: int, rate: float) -> dict:
    latencies: list[float] = []
    seen: set[str] = set()
    sent: dict[str, float] = {}
    stats = {"connected": 0, "dropped": 0}

    async def listen() -> None:
        try:
            async with server.viewer() as c:
                async with c.stream("GET", "/api/alerts/messages/stream", timeout=httpx.Timeout(30, read=None)) as r:
                    stats["connected"] += 1
                    async for chunk in r.aiter_bytes():
                        now = time.time()
                        for m in re.findall(rb"stress-([0-9a-f]{8})", chunk):
                            key = m.decode()
                            if key in sent:
                                latencies.append((now - sent[key]) * 1000)
                                seen.add(key)
        except httpx.HTTPError:
            stats["dropped"] += 1
        except asyncio.CancelledError:
            raise

    async with Canary(server) as canary:
        tasks = [asyncio.create_task(listen()) for _ in range(listeners)]
        await asyncio.sleep(2)
        n, errors, first_error, end = 0, 0, "", time.time() + seconds
        async with server.viewer() as sender:
            while time.time() < end:
                key = f"{n:08x}"
                sent[key] = time.time()
                r = await sender.post("/api/alerts/messages/send", json={"text": f"stress-{key}", "from": "stress"})
                if r.status_code != 200:
                    errors += 1
                    first_error = first_error or f"{r.status_code} {r.text[:120]}"
                n += 1
                await asyncio.sleep(1 / rate)
        await asyncio.sleep(2)
        for t in tasks:
            t.cancel()
        await asyncio.gather(*tasks, return_exceptions=True)
        res = {"listeners": listeners, "sent": n, "send_errors": errors, "delivered_messages": len(seen),
               "delivery_ms": summarize(latencies), "canary": canary.result(), **stats}
    table(f"alerts: {n} messages at {rate}/s to {listeners} listeners", ["connected", "dropped", "send errors", "reached anyone", "delivery p50", "p95", "p99", "max", "canary p99"],
          [[stats["connected"], stats["dropped"], errors, len(seen), res["delivery_ms"]["p50"], res["delivery_ms"]["p95"],
            res["delivery_ms"]["p99"], res["delivery_ms"]["max"], res["canary"]["p99"]]])
    if first_error:
        print(f"  first send error: {first_error}")
    return res


# -- scenario: modules switched on and off under load --------------------------------------------------------------
async def scenario_modules(server: Server, cycles: int, viewers: int, keep: tuple = ()) -> dict:
    res: dict = {"cycles": cycles, "modules": {}}
    async with Canary(server) as canary, server.admin() as admin:
        listing = (await admin.get("/api/admin/modules")).json()
        items = listing if isinstance(listing, list) else listing.get("modules", [])
        ids = [m["id"] for m in items if m.get("id") not in ("intercom_remote", "remote_access") + keep]
        stats = {"connected": 0, "refused": 0, "dropped": 0, "events": 0, "max_gap_s": 0.0}
        holders = [asyncio.create_task(_viewer_stream(server, "/stream?stream=translation&lang=SPANISH", cycles * 6, stats))
                   for _ in range(viewers)]
        await asyncio.sleep(2)
        before = server.sampler.rows[-1] if server.sampler and server.sampler.rows else {}
        for mid in ids:
            base_threads, base_fds = _threads(server.proc.pid), _fds(server.proc.pid)
            times, failures = [], 0
            for _ in range(cycles):
                for on in (True, False):
                    t = time.perf_counter()
                    r = await admin.post(f"/api/admin/modules/{mid}", json={"enabled": on})
                    times.append((time.perf_counter() - t) * 1000)
                    failures += r.status_code != 200
            await asyncio.sleep(2.5)            # let a stopping thread finish before counting
            res["modules"][mid] = {**summarize(times), "failures": failures,
                                   "threads_added": _threads(server.proc.pid) - base_threads,
                                   "fds_added": _fds(server.proc.pid) - base_fds}
        for h in holders:
            h.cancel()
        await asyncio.gather(*holders, return_exceptions=True)
        res["canary"] = canary.result()
        res["viewers"] = stats
        res["threads_before"] = before.get("threads")
    table(f"modules: {cycles} on/off cycles each, {viewers} viewers held open; canary p99 {res['canary']['p99']} ms, max {res['canary']['max']} ms", ["module", "switches", "p50 ms", "p95 ms", "max ms", "failures", "threads left", "files left"],
          sorted(([m, s["n"], s["p50"], s["p95"], s["max"], s["failures"], s["threads_added"], s["fds_added"]] for m, s in res["modules"].items()), key=lambda r: -r[4]))
    return res



# -- scenario: talkback readers and the crew's talkback page --------------------------------------------------------
TALK_LANES, TALK_PIN = 8, "246810"


async def scenario_talkback(server: Server, seconds: float, ladder: list[int]) -> dict:
    """Eight lanes, guests reading them with the PIN, and operator pages polling. Rehearsal opens no transcription session,
    so no words flow here: this loads the feed connections and the routes, not the text."""
    out: dict = {"steps": []}
    async with Canary(server) as canary, server.admin() as admin:
        lanes = [{"id": f"l{n}", "name": f"Lane {n}", "lane": n} for n in range(1, TALK_LANES + 1)]
        for path, body in (("settings", {"lanes": lanes}), ("pin", {"pin": TALK_PIN})):
            r = await admin.put(f"/api/admin/talkback/{path}", json=body)
            if r.status_code != 200:
                raise SystemExit(f"cannot set up talkback ({path}): {r.status_code} {r.text[:300]}")
        async with server.viewer() as c:
            r = await c.post("/talkback/api/unlock", json={"pin": TALK_PIN})
            if r.status_code != 200:
                raise SystemExit(f"the talkback PIN was refused: {r.status_code} {r.text[:200]}")
            cookie = "; ".join(f"{k}={v}" for k, v in r.cookies.items())

        polls: dict[str, list[float]] = {"/api/admin/talkback": [], "/api/admin/talkback/levels": []}
        poll_errors = 0

        async def poll(path: str, every: float) -> None:
            nonlocal poll_errors
            async with server.admin() as c:
                while True:
                    t = time.perf_counter()
                    try:
                        poll_errors += (await c.get(path)).status_code != 200
                    except httpx.HTTPError:
                        poll_errors += 1
                    polls[path].append((time.perf_counter() - t) * 1000)
                    await asyncio.sleep(every)

        async def read(lane: str, hold: float, stats: dict) -> None:
            t = time.perf_counter()
            try:
                async with server.viewer(headers={"cookie": cookie}) as c:
                    async with c.stream("GET", f"/stream?stream=talkback&lane={lane}", timeout=httpx.Timeout(30, read=None)) as r:
                        if r.status_code != 200:
                            stats["refused"] += 1
                            return
                        stats["connected"] += 1
                        first, end = True, time.time() + hold
                        async for chunk in r.aiter_bytes():
                            if first:
                                stats["first_ms"].append((time.perf_counter() - t) * 1000)
                                first = False
                            stats["events"] += chunk.count(b"\n\n")
                            if time.time() > end:
                                return
                        stats["closed_early"] += 1
            except httpx.HTTPError:
                stats["dropped"] += 1

        # Five operator pages: each redraws every second and reads the meter four times a second.
        pollers = [asyncio.create_task(poll(path, every)) for _ in range(5)
                   for path, every in (("/api/admin/talkback", 1.0), ("/api/admin/talkback/levels", 0.25))]
        for viewers in ladder:
            stats = {"connected": 0, "refused": 0, "dropped": 0, "closed_early": 0, "events": 0, "first_ms": []}
            mark = canary.mark()
            # A quiet feed sends a heartbeat every 15 s, which is also when a reader past its time leaves.
            await asyncio.gather(*(read(f"l{i % TALK_LANES + 1}", seconds, stats) for i in range(viewers)))
            step = {"viewers": viewers, **stats, "first_ms": summarize(stats["first_ms"]), "canary": canary.since(mark)}
            out["steps"].append(step)
            table(f"talkback, {viewers} readers over {TALK_LANES} lanes",
                  ["connected", "refused", "dropped", "closed early", "events", "first frame p99 ms", "canary p99", "canary max"],
                  [[stats["connected"], stats["refused"], stats["dropped"], stats["closed_early"], stats["events"],
                    step["first_ms"]["p99"], step["canary"]["p99"], step["canary"]["max"]]])
        for t in pollers:
            t.cancel()
        await asyncio.gather(*pollers, return_exceptions=True)

        async with server.viewer() as c:
            wrong = [(await c.post("/talkback/api/unlock", json={"pin": "000000"})).status_code for _ in range(40)]
        out["wrong_pins"] = {str(k): wrong.count(k) for k in sorted(set(wrong))}
        out["polls"] = {p: summarize(v) for p, v in polls.items()}
        out["poll_errors"] = poll_errors
        out["canary"] = canary.result()
    table(f"talkback operator pages: {poll_errors} errors", ["route", "n", "p50", "p95", "p99", "max"],
          [[p, v["n"], v["p50"], v["p95"], v["p99"], v["max"]] for p, v in out["polls"].items()])
    print(f"  40 wrong PINs answered: {out['wrong_pins']}")
    return out


# -- the command line -------------------------------------------------------------------------------------------
def ints(text: str) -> list[int]:
    return [int(x) for x in text.split(",") if x.strip()]


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("scenario", choices=["http", "sse", "alerts", "modules", "talkback", "all"])
    ap.add_argument("--seconds", type=float, help="per step (http, sse, alerts)")
    ap.add_argument("--steps", default="10,50,200", help="http: concurrent workers, one step each")
    ap.add_argument("--viewers", default="50,200,500", help="sse: viewers held open, one step each; modules: how many")
    ap.add_argument("--listeners", type=int, default=100, help="alerts: pages listening")
    ap.add_argument("--rate", type=float, default=20, help="alerts: messages per second")
    ap.add_argument("--cycles", type=int, default=10, help="modules: on/off cycles per module")
    ap.add_argument("--loaded", action="store_true",
                    help="first load Relay like a busy show: NDI cameras, the audio bus full, 32 meters (see Load)")
    ap.add_argument("--ndi", default="1080:4,720:2", help="with --loaded: cameras as size:count, sizes 1080, 720, 480")
    ap.add_argument("--max-underruns", type=int,
                    help="with --loaded: exit 1 when any NDI sound output underruns more than this during a scenario (#780); "
                         "each of a lane's dry spells counts once")
    ap.add_argument("--quick", action="store_true", help="short runs, to check the harness works")
    ap.add_argument("--out", default=str(REPO / "stress-results"))
    args = ap.parse_args()

    if args.max_underruns is not None and not args.loaded:
        ap.error("--max-underruns needs --loaded")
    quick = args.quick
    seconds = args.seconds or (5 if quick else 30)
    steps = [5, 20] if quick else ints(args.steps)
    ladder = [20] if quick else ints(args.viewers)
    which = ["http", "sse", "alerts", "modules", "talkback"] if args.scenario == "all" else [args.scenario]
    results: dict = {"started": time.strftime("%Y-%m-%d %H:%M:%S"), "scenarios": {}}
    for name in which:
        print(f"\n=== {name} ===")
        t0 = time.time()
        PRE_ENABLED[:] = (["ndi"] if args.loaded else []) + (["talkback"] if name == "talkback" else [])
        with Server() as server:
            ndi = args.ndi if args.loaded else None
            if name == "http":
                res = asyncio.run(with_load(server, ndi, scenario_http(server, seconds, steps)))
            elif name == "sse":
                res = asyncio.run(with_load(server, ndi, scenario_sse(server, seconds, ladder)))
            elif name == "alerts":
                res = asyncio.run(with_load(server, ndi, scenario_alerts(server, seconds, 10 if quick else args.listeners, args.rate)))
            elif name == "talkback":
                res = asyncio.run(with_load(server, ndi, scenario_talkback(server, seconds, ladder)))
            else:
                res = asyncio.run(with_load(server, ndi, scenario_modules(server, 2 if quick else args.cycles,
                                                                          5 if quick else ladder[0], keep=("ndi",))))
            res["server"] = server.resources()
        results["scenarios"][name] = res
        s = res["server"]
        if s:
            print(f"\nserver: rss {s['rss_start_mb']} -> {s['rss_end_mb']} MB (peak {s['rss_peak_mb']}, "
                  f"{s['rss_growth_mb_per_min']} MB/min), cpu mean {s['cpu_pct_mean']}% peak {s['cpu_pct_peak']}%, "
                  f"threads {s['threads_start']} -> {s['threads_end']}, open files {s['fds_start']} -> {s['fds_end']}")
        results["scenarios"][name]["seconds"] = round(time.time() - t0, 1)
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    path = out / f"stress-{time.strftime('%Y%m%d-%H%M%S')}.json"
    path.write_text(json.dumps(results, indent=1, default=float))
    print(f"\nwrote {path}")
    if args.max_underruns is not None:
        over = [f"{name} {i}: {n}" for name, r in results["scenarios"].items()
                for i, n in r.get("load", {}).get("underruns_during", {}).items() if n > args.max_underruns]
        if over:
            print(f"FAIL: more than {args.max_underruns} underruns ({', '.join(over)})")
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
