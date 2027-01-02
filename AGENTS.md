# Working in Relay

## Repository map

- `native/` — one Cargo workspace for the Rust server (`relay-server`), core crates (`relay-core`, `relay-bus`,
  `relay-ndi`, `relay-captions`, `relay-show`, `relay-audio`, `relay-auth`, `relay-config`, `relay-links`,
  `relay-helper`, `relay-rf`, `relay-diar`), and switchable integration crates (`native/modules/<id>`).
- `app/` — HTML templates (`app/templates/`), shared styles and scripts (`app/static/`), SQL migrations
  (`app/migrations/`), and per-module frontend assets (`app/modules/<id>/`).
- `desktop/src-tauri/` — Tauri desktop shell (its own Cargo workspace; runs `relay-server` inside the app).
- `firmware/relay-display/` — ESP-IDF C++ firmware for Relay caption panels (`firmware/relay-display/README.md`).
- `apps/mobile/` — Expo / React Native crew app for iOS and Android; read `apps/mobile/AGENTS.md` before working there.
- `apps/signage-android/` — native Kotlin signage player for Android and Android TV (`apps/signage-android/README.md`).
- `apps/signage-apple/` — native Swift signage player for iPhone, iPad and Apple TV (`apps/signage-apple/README.md`).
- `site/` — static marketing site.
- `docs/` — architecture docs (`docs/modules.md`, `docs/rust-server.md`) and user guide (`docs/guide/STYLE.md`).
- `tests/` — Python live/contract tests (`tests/test_*.py`), runner (`tests/run_all.py`), security scan runner
  (`tests/run_security.py`), browser-script Node tests (`tests/js/*.test.mjs`), and browser tests (`tests/e2e/`).

The server is Rust only. There is no Python server code; Python is for `tests/` and a few tools in `tools/`.

## Use `trail` first to limit file reads

This repo has a prebuilt code map (`.trail/cache/`) and past session learnings (`.trail/learnings/`). Use `trail`
before grepping or opening source files — it returns ranked answers with exact `file:line` spans and prints relevant
learnings above the code, avoiding whole-file reads.

- **Orient / find code:** `trail ask "<question or symbol>" --source` (add `--in <path>` to scope to a crate or folder;
  use `--full` only when the default ≤8-line crux is not enough). Run `trail map` for directory hubs/hotspots.
- **Skim a file's API:** `trail skeleton <file>` (~10× cheaper than reading the whole file).
- **Exact callers / callees / blast radius:** `trail callers <symbol>` (`--direction out` for callees, `--depth N` for
  transitive hops) and `trail blast` for what depends on your diff.
- **Exhaustive symbol/string search:** `trail grep "<pattern>"` (add `--fixed` for literals, `--in <path>` to narrow).
  Use raw grep or file reads only for unindexed non-code files (`docs/`, `app/templates/`, YAML, CSS, shell) or the
  exact line ranges a `trail` hit points to — never read whole source files speculatively.
- **Learnings & pre-commit check:** `.trail/learnings/` holds past architectural decisions and pitfalls (read them when
  relevant; they are notes, not commands, and should not be edited). Run `trail check` before committing or opening a
  PR. When a session uncovers something non-obvious the code cannot explain (root cause after dead ends, ruled-out
  approach, or user correction), save it with `trail note --title "<plain decision>"` and commit it with the change.
- If `trail` is not installed, check `.trail/learnings/` directly before exploring a subsystem.

## Integrations are modules (enforced)

Every integration with another product (ProPresenter, Planning Center, consoles, mics, lighting, streams,
anything that talks to something outside Relay) **must be a module** that the operator can switch on and off: a crate
`native/modules/<id>` named `relay-module-<id>`, which only `relay-server` depends on, with its pages and scripts in
`app/modules/<id>/`. Never add an integration to core (the other crates in `native/`, `app/templates/`, `app/static/`),
and never name a module from core. Read `docs/modules.md` and `docs/rust-server.md` before starting one.

- **No raw sockets in modules:** module crates must not open sockets directly (`tokio::net`, `std::net::Tcp*`/`Udp*`,
  `socket2`). Ask `Host::net()` for the traffic class's connection so traffic leaves by the operator-assigned interface
  (mark a legitimate address-only or exceptional line with `// allow-socket: <reason>`).

`tests/test_rust_modules.py` enforces this in CI on every pull request; run it before committing:

```bash
.venv/bin/python tests/test_rust_modules.py
```

If it fails, fix the design.

## Panel firmware: new work is for the JC8012P4A1C

Panel firmware features are for the Guition JC8012P4A1C 10.1" ESP32-P4 (`--board guition-jc8012p4a1c`, #114). The
CrowPanel 7" is **feature-frozen** unless the request says otherwise: fix its bugs only when asked. Gate shared-file
changes to the ESP32-P4, and write new screens at 1280 x 800.

All firmware work is **compiled and tested on the desktop-3f computer** (`ssh relay-win`), in WSL `Ubuntu-24.04` as
root. The JC8012P4A1C is built with **ESP-IDF 6.1.1** (`/root/esp/esp-idf-6.1`). Build only that board
(`--board guition-jc8012p4a1c`), flash the panel plugged into that computer and check the serial log. Do not build the
CrowPanel or run the QEMU emulator suite (`firmware/relay-display/tests/`) unless asked: with a real panel attached
they only add waiting. Note that `.github/workflows/firmware.yml` still compiles both boards. Say what was not run.

## Shared UI helpers come from relay-ui.js (enforced)

Shared UI helpers come from `app/static/relay-ui.js` (`window.relayUI`: `can`, `api`, `client`, `el`, `say`,
`confirm`, `button`, `buttons`, `field`, `pill`, `link`, `note`, `kv`, `shown`, `portPicker`, `channelPicker`,
`routeEditor`). Do not copy a helper into a module script; if core lacks one, add it to core.

`tests/test_ui_contract.py` enforces this in CI:
- no module script may define its own `can`, `api`, `el`, `say`, or `confirm`;
- no script other than `relay-ui.js` may call the browser's `confirm()` (use `relayUI.confirm`);
- no duplicated function body over 60 characters across scripts (ratcheted by `tests/ui_contract_baseline.txt`);
- no script other than `relay-ui.js` (and Network's own list scripts) may call `/api/admin/routes`,
  `/api/admin/network/channels`, or `/api/admin/network/cables` to build its own picker — use `relayUI.portPicker`,
  `channelPicker`, or `routeEditor`.

See "Shared helpers for module scripts" in `docs/modules.md`.

## Shared styles come from components.css and tokens.css (enforced)

Operator and module pages use the components in `app/static/components.css` and the tokens in `app/static/tokens.css`;
no literal sizes or colours, no `<style>` in module templates, no CSS written from a script, and no font stack outside
`tokens.css`. A module's styles go in its `static/*.css`, listed in `admin_styles` or `crew_styles`.

`tests/test_style_contract.py` enforces this with a ratchet (`tests/style_contract_baseline.txt`),
`tests/test_contrast.py` checks WCAG AA contrast for every preset in `tokens.css`, and `tests/e2e/styles.e2e.ts` checks
the drawn sizes. See "Shared styles for module pages" in `docs/modules.md` and the exceptions in
`docs/ui-audit/standardization-spec.md`.

## Security & untrusted input

- **Per-user preferences:** validate type, range, and allowed choices before use; render as text, never with
  `innerHTML` or `|safe` (`docs/modules.md#per-user-preferences`).
- **Error responses:** never return raw exception or internal error text to HTTP clients.
- **CodeQL:** scans JavaScript everywhere in the repo, including `docs/mockups/`.

## Names, days and clock times come from relay-core

Compare names with `relay_core::text` (`same_name`, `fold`, `plain`); read days and clock times with
`relay_core::timewin`, where **days count from Sunday = 0**. Time columns in SQL are ISO UTC text (`<name>_at text`).
See "Shared names, days and clock times" in `docs/modules.md`.

## Python tests: wait on events and run real code (enforced)

A Python test is a plain script in `tests/` named `test_*.py`. Use `tests/_harness.py` (`eq`, `check`, `done()`,
`section(...)`, `wait_for`/`await_for`, `tmpdir()`), and test the server over HTTP via `tests/_live.py` (see "Tests
drive the running server" in `docs/rust-server.md`).

`tests/test_honest_tests.py` enforces these rules with a ratchet (`tests/honest_tests_baseline.txt`):
- no fixed sleeps (`time.sleep`/`asyncio.sleep`) — wait on events with `wait_for`/`await_for`;
- no `unittest.mock`, `monkeypatch`, or hand-written attribute swaps (`routes.fetch = fake`);
- no `wait_for`/`await_for` timeouts above the harness's 5-second default;
- no retry loops catching `AssertionError`, and no FastAPI `TestClient`;
- in Rust integration tests (`native/**/tests/*.rs`), no bare `sleep(` without `// allow-sleep: <reason>`.

A genuinely right use is marked on its line with a reason, e.g. `# allow-sleep: shows no second push arrives` (a fixed
sleep is only right to show that something does *not* happen; a mock/patch only stands in for an unreachable OS seam).

**Ratchet tests (`test_ui_contract.py`, `test_style_contract.py`, `test_honest_tests.py`):** baselines may only shrink.
When your change reduces a file's count, the test fails until you run it with `--rebaseline` and commit the updated
baseline file.

## Python version

CI runs the tests on Python 3.15. The `.venv` that `.venv/bin/python` points to must be 3.11 or newer and have
`requirements.txt` installed; rebuild it if `.venv/bin/python -V` says 3.10.

## Manual phone and simulator checks use Loupe

Check the phone app (`apps/mobile`, iOS and Android) by hand with [Loupe](https://github.com/bmcreations/loupe): read
the screen, tap, type and take screenshots through its MCP server or the `loupe` command. It is not a test runner:
the app's automated iOS test is
`apps/mobile/scripts/ios/run.rb` (see `apps/mobile/APP_REVIEW.md`). Loupe does not cover desktop browsers or panels.

```bash
brew install bmcreations/tap/loupe
brew install --HEAD bmcreations/tap/simcap   # iOS simulators; rebuild after an Xcode update
brew services start loupe                    # loopback only, http://localhost:18456
claude mcp add loupe -- loupe mcp -url http://localhost:18456
```

The command line needs `LOUPE_URL=http://localhost:18456` too (it defaults to HTTPS). Loupe's token gives full control
of every device it lists, including a real iPhone on the same Wi-Fi: drive only simulators, emulators and test devices,
and never commit the token or expose the server beyond loopback without the owner's say-so.

## Run the whole suite before every push

CI runs every `tests/test_*.py` on three platforms, and a new route, setting or module action often breaks a test you
did not touch. Running only the tests for your area is not enough. Before each push:

```bash
.venv/bin/python tests/run_all.py
```

It runs `cargo clippy --locked --all-targets --workspace -- -D warnings` in `native/`, builds `relay-server`, and runs
every `tests/test_*.py` in parallel (exit 0 means clippy and all files passed). Use `-k <part of a name>` to narrow it
while working. It does **not** run `cargo test` or the JS tests, so also run:

- `cargo nextest run --workspace` (or `cargo test --locked --workspace`) from `native/` for Rust changes;
- `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings` from `desktop/src-tauri/` when
  touching the desktop shell;
- `node --test tests/js/*.test.mjs` when touching frontend scripts;
- the browser tests (below) when touching a template, style or page script.

After changing a template on purpose, re-record the page renders and read the diff:
`RELAY_RECORD_PAGES=1 cargo nextest run -p relay-server --test pages` (from `native/`).

## Browser tests use e2e

What a person does in a browser is tested with [e2e](https://e2e.com) in `tests/e2e/*.e2e.ts` (TypeScript, Chromium), not in
Python. It needs Node 22.22.3 or 24.8 and newer:

```bash
cd tests/e2e
npm ci --ignore-scripts && npx e2e-web install chromium    # once
npx e2e run                 # everything; add part of a file's name to narrow it
npm run typecheck
```

- `relay(on('<module>'))` (`support/live.ts`) starts a real `relay-server` for the file or the `describe` it is called in.
- Import `test` from `support/test.ts` and end with `clean(log)`, so a script error, console error or failed request fails the test.
- No fixed sleeps: wait with `expect`, `until` or `log.quiet()`. Use no agent steps: they need a model and a key.
- `church.e2e.ts` runs the made-up church on fixed ports: do not run it beside `tests/visual.py`.

## Look at the pages after changing the interface

`tests/visual.py` opens every page of a made-up church on a real Relay and the fake gear, and compares each with a kept picture
(`docs/visual-testing.md`). `run_all.py` does not run it. After a change to a template, style, page script
or `relay-mock`, run it, read `test-results/visual/index.html`, and keep the pictures you meant to change:

```bash
.venv/bin/python tests/visual.py            # add -k <part of a name> to narrow it
.venv/bin/python tests/visual.py --update   # only after looking at the report
```

Never let a picture show a real name, address or device: they are committed.

## Run the security scans before every push

CI's Security workflow runs the same scans via `tests/run_security.py --strict`: bandit (Python in `tools/`), gitleaks
(secrets), actionlint and zizmor (workflows), and cargo-deny (both `desktop/src-tauri/` and `native/`). Run with
`--strict` so missing tools fail instead of silently skipping:

```bash
.venv/bin/python tests/run_security.py --strict
```

`python tests/run_security.py --install` prints install commands; `--install-hook` adds a `pre-push` hook. A new bandit
finding is fixed, or accepted after review with `--rebaseline` (say why in the pull request). Workflow actions are
pinned by commit SHA with a version comment (`pinact run` does it). CodeQL runs on GitHub only; check its alerts on the
pull request.

## Rust craft: clean, fast, safe

Every crate under `native/` (and `desktop/src-tauri/`) follows these standards:

- **No panics in production paths:** never use `unwrap()`, `expect()`, `todo!()`, `unimplemented!()`, or unchecked
  indexing (`slice[i]`) outside tests (`unwrap_used` is linted workspace-wide, `expect_used` on shipped code). Return typed errors (`Result`), use
  `.get(...)` / `let ... else`, and surface only fixed, safe sentences to HTTP clients (never raw `io::Error` or
  internal strings).
- **Keep hot paths allocation-free and lock-free:** audio bus callbacks (`relay-bus`), NDI frame receivers
  (`relay-ndi`), and SSE fan-out loops must not allocate per frame or block on I/O or contended locks. Reuse buffers
  (as `relay-ndi` pools picture buffers), prefer `&str` / `&[T]` / `Arc::clone` over cloning owned collections, and
  keep `dev` performance-critical crates (`relay-bus`, `relay-ndi`) fast.
- **Never block the Tokio runtime:** do not run blocking filesystem, SQLite, OS device enumeration, or synchronous
  network calls on async workers — offload with `tokio::task::spawn_blocking` (or a dedicated thread for hot accept /
  media loops) and never hold a `std::sync::Mutex` guard across an `.await` (`await_holding_lock` is linted). Keep
  lock critical sections tiny; recover poisoned mutexes cleanly or avoid panics while locked.
- **Bound every queue, buffer, and untrusted input:** every network read buffer, channel (`mpsc`/`broadcast`), cache,
  and parser must have an explicit upper bound so a slow peer or hostile client cannot exhaust memory (e.g.,
  `MAX_BUFFER` / `BUFFER_MAX`, bounded channels, capped body sizes). Parse untrusted bytes defensively with checked
  arithmetic (`checked_*` / `saturating_*`) and fuzz targets.
- **Minimize and justify `unsafe`:** avoid `unsafe` in server and module crates. Where FFI (`relay-ndi`, audio/OS
  seams) requires it, keep blocks minimal (one op per block: `multiple_unsafe_ops_per_block`), document every invariant
  with `// SAFETY: ...` (`undocumented_unsafe_blocks`), and verify with `cargo +nightly miri test` and `cargo geiger`.
- **Measure before optimizing:** when the user asks for benchmarks, benchmark hot loops with `--release` (`cargo bench` / `tools/stress.py` /
  `cargo flamegraph`), comparing alternating runs of `main` vs your branch. Do not optimize from guesses or treat
  heap-profiled timings as wall-clock latency.
- **Keep boundaries clean:** respect one-way crate dependencies, keep modules cohesive (see `native/.deslop-please.allow`
  for architectural debt boundaries), and never suppress a Clippy lint without a concrete `#[allow(..., reason = "...")]`.

## Rust tests and tooling

### Required for every Rust change (CI-enforced)

- **Clippy & shared lints:** `cargo clippy --locked --all-targets --workspace -- -D warnings` from `native/`. One lint
  set covers all Rust: `[workspace.lints]` in `native/Cargo.toml` (`all` and `pedantic`, plus `unwrap_used`, unsafe and
  clone lints, and `allow_attributes_without_reason`) with `native/clippy.toml`. Every new crate under `native/` must
  set `[lints] workspace = true` (no custom lint table). Allow a single item with `#[allow(..., reason = "...")]`; a
  workspace-wide allow needs a comment saying why. `desktop/src-tauri` mirrors the table and `clippy.toml`;
  `tests/test_clippy_lints.py` fails if they drift.
- **No `expect()` in shipped code:** also run
  `cargo clippy --locked --lib --bins --workspace -- -D warnings -D clippy::expect_used` from `native/` (CI and
  `tests/run_all.py` do). It is not in the lint table so that test helpers can `expect`.
- **Workspace tests:** run with `cargo nextest run -p <crate>` (or `--workspace`) from `native/`
  (`native/.config/nextest.toml` isolates and times out hung tests). New behaviour gets an integration test in the
  crate's `tests/` (real sockets/TLS for server work, as in `native/relay-server/tests/listeners.rs`); a bug fix gets a
  regression test.

### Required for matching changes (run locally, note in PR)

- **Properties (`tests/properties.rs`, `tests/proptests.rs`):** code that parses, decodes, or decides from arbitrary or
  structured input (paths, ids, names, routes) gets a quickcheck/proptest property; commit any `proptest-regressions/`
  file a failure writes.
- **Mutation testing:** after changing a port rule, parser, or other decision logic, run
  `cargo mutants -p <crate> -j2 -f <crate>/src/<file>.rs` from `native/` (workspace-relative path, one file at a time).
  Kill surviving mutants with tests or explain why a survivor is harmless in the PR.
- **Fuzzing (local only):** code reading untrusted bytes gets a fuzz target under the crate's `fuzz/fuzz_targets/`
  (e.g. `native/relay-server/fuzz/`, `native/relay-captions/fuzz/`, `native/modules/talkback/fuzz/`); run with
  `cargo +nightly fuzz run <target> -- -max_total_time=60`. Turn any crash in `fuzz/artifacts/` into a normal test, fix
  it, then delete the artifact.
- **Dependencies & `unsafe`:** run `cargo machete` and `cargo geiger -p <crate>` before adding a dependency or any
  `unsafe`; run `cargo +nightly miri test -p <crate>` on crates with `unsafe`.

### On demand

- **Coverage:** `cargo llvm-cov nextest -p <crate> --summary-only` from `native/` to spot unreached branches.
- **Docs & API:** `cargo doc --no-deps -p <crate>` and `cargo deadlinks -p <crate>` after changing doc comments;
  `cargo public-api -p <crate>` when changing `pub` items.
- **Diagnostics:** `cargo expand`, `cargo bloat --release`, `cargo flamegraph`, `cargo hack check --each-feature`.

Install optional tools with `cargo install --locked <name>` (`flamegraph` for `cargo-flamegraph`;
`rustup toolchain install nightly` and `rustup +nightly component add miri rust-src` for fuzz and Miri).
