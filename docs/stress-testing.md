# Stress-testing Relay

`tools/stress.py` loads a throwaway Relay and shows where it slows down. Nothing real is touched: each scenario starts
`relay-server` on ports 18080 and 18443 with its own config and database, in rehearsal mode (`RELAY_DEMO=1`, canned
captions, no OpenAI), signs up an Owner, and stops it afterwards. Build the release binaries first:

```bash
cargo build --release --manifest-path native/Cargo.toml -p relay-server -p relay-ndi --bin relay-server --example stress_camera
```

```bash
.venv/bin/python tools/stress.py all --quick          # 3 to 4 minutes: check everything runs
.venv/bin/python tools/stress.py http --steps 10,50,200 --seconds 30
.venv/bin/python tools/stress.py sse --viewers 50,200,500 --seconds 30
.venv/bin/python tools/stress.py alerts --listeners 200 --rate 30
.venv/bin/python tools/stress.py modules --cycles 20 --viewers 50
.venv/bin/python tools/stress.py talkback --viewers 50,200,500
.venv/bin/python tools/stress.py http --loaded        # with NDI cameras, the audio bus full and 32 meters
```

| Scenario | Load | What it shows |
|---|---|---|
| `http` | Viewer pages, static files and `/api/admin` reads at rising concurrency | Slow or failing routes (p50/p95/p99 per route) |
| `sse` | Caption viewers held open on `/stream` | How many viewers one process carries; silences and drops |
| `alerts` | Stage messages sent at a rate to many `/alert` pages | Send-to-screen latency, lost messages |
| `talkback` | Guests reading eight talkback lanes and operator pages polling; no words flow, as rehearsal opens no session | Reader connections, page route latency, the wrong-PIN limit |
| `modules` | Every module switched on and off, with viewers connected | Switches that hold up the server, leaked threads |

Every scenario also runs a **canary**: `/api/targets` asked ten times a second. If its latency jumps while a load runs,
something the load reached held up the server; the p99 and max next to each step are that lag. The server's memory, CPU,
threads and open files are sampled every two seconds, so growth shows as MB per minute and a thread or file count that
does not come back.

`--loaded` needs an NDI runtime. A run that is cut off can leave synthetic cameras (`stress_camera`) running, which skew
later numbers: check for them before measuring.

Results are written to `stress-results/` (ignored by git) as JSON. If the server logged an error, its log is kept and the
path printed.

## Reading the numbers

- Canary p99 over about 100 ms under moderate load means something is blocking the async runtime's threads.
- `rss` growing in the `sse` and `modules` runs after the load stops means a per-connection or per-switch leak.
- Threads or open files that rise on every module cycle are listeners that do not close.
- The load generator shares the machine with the server, so absolute requests per second are a floor, not a limit. Compare
  runs on the same machine before and after a change.
- On macOS, `sse` can report dropped viewers that are `ECONNRESET` while connecting. The system keeps at most
  `kern.ipc.somaxconn` (128) connections waiting to be accepted, whatever the server asks for, and resets the rest; the
  500 viewers all connect within a few hundredths of a second. The server accepts on a thread of its own, which halves
  the losses but cannot rule them out (500 viewers, 20 runs on one Mac: median 38 lost, against 160 before). The count
  varies widely from run to run, so compare many runs, alternating the builds. Connects spread 0.5 ms apart all succeed,
  and real viewers retry.

## Not covered

The remote intercom (it needs a Cloudflare tunnel) and anything that needs real hardware.
