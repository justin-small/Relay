# relay-ndi: Relay's NDI engine in Rust (issue 606)

Everything of the NDI module (`native/modules/ndi/`) that talks to NDI or crunches what it carries. The module keeps the web
routes, settings, discovery and output bookkeeping.

```bash
cd native    # one Cargo workspace for everything Rust (docs/rust-server.md)
cargo test -p relay-ndi
cargo clippy --locked --all-targets -p relay-ndi -- -D warnings
```

`examples/stress_camera.rs` is the synthetic camera `tools/stress.py --loaded` runs.

| Module | What it does |
| --- | --- |
| `ffi.rs` | The slice of the NDI 6 C API Relay uses, declared by hand and resolved with dlopen at run time |
| `find.rs` | The finder: sources through discovery servers, extra IPs, groups and mDNS |
| `recv.rs` | One receiver: a thread calls capture in a loop and queues pictures, sound and sender metadata |
| `send.rs`, `route.rs` | Senders (BGRA or UYVY, with float audio) and routed outputs |
| `scopes.rs` | Waveform, RGB parade, vectorscope, histogram, readouts, alarms |
| `audio.rs` | Levels, true peak, EBU R128 loudness, correlation, spectrum |
| `picture.rs` | Pixel format to RGB, scaling, JPEG |
| `patterns.rs` | Test patterns, motion, blending, tone |

## The NDI runtime is never linked or shipped

NDI's licence lets an app ship its libraries only under an EULA carrying NDI's terms, so Relay does not. `ffi.rs` opens
the operator's own install at run time: `NDI_RUNTIME_DIR_V6`, then `/usr/local/lib` and the NDI SDK folder on macOS, then
the system search path. That is why a build needs neither the SDK nor its headers. The structs in `ffi.rs` follow the SDK 6
headers; a change to NDI's ABI would need them checked.

## Proved against real NDI (2026-11-21, macOS, NDI 6 runtime)

A separate process sends 1080p30 UYVY with a -23 dBFS stereo tone through this crate's sender; another receives it. The
cyndilib column is the Python engine this replaced.

| | Rust engine | cyndilib |
| --- | --- | --- |
| Frames a second received (30 sent) | 30.1 | 13.1 |
| Late frames, gaps over 150 ms (10 s) | 0, 0 | not measured |
| Picture scopes, per 1080p UYVY frame | 4.9 ms | 11.4 to 12.9 ms (numpy) |
| Audio meter, per 33 ms chunk | 0.07 to 0.1 ms | 0.8 to 1.0 ms |
| Viewer JPEG at 960 wide, per frame | 7.7 ms | 19.8 ms (numpy and Pillow) |
| Moving test pattern, per 1080p frame | 0.9 ms | 8.5 ms |

The scopes, the audio meter and the test patterns matched the Python versions when they were replaced. Not proved: an HX
or hardware sender, a busy network, Windows and Linux (CI builds and tests there, but nobody has received a real stream on
them).
