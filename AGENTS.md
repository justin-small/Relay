# Working in Relay

## Integrations are modules (enforced)

Every integration with another product (ProPresenter, Planning Center, consoles, mics, lighting, streams,
anything that talks to something outside Relay) **must be a module** that the operator can switch on and off: a crate
`native/modules/<id>` named `relay-module-<id>`, which only `relay-server` depends on, with its pages and scripts in
`app/modules/<id>/`. Never add an integration to core (the other crates in `native/`, `app/templates/`, `app/static/`),
and never name a module from core. Read `docs/modules.md` and `docs/rust-server.md` before starting one.

`tests/test_rust_modules.py` enforces this in CI on every pull request; run it before committing:

```bash
.venv/bin/python tests/test_rust_modules.py
```

If it fails, fix the design.

The server is Rust only. There is no Python server code; Python is for the tests in `tests/` and a few tools.

## Panel firmware: new work is for the JC8012P4A1C

Panel firmware features are for the Guition JC8012P4A1C 10.1" ESP32-P4 (`--board guition-jc8012p4a1c`, #114). The
CrowPanel 7" is **feature-frozen** unless the request says otherwise: keep it building and passing its checks, and
fix its bugs only when asked.

All firmware work is **compiled and tested on the desktop-3f computer** (`ssh relay-win`), in WSL `Ubuntu-24.04` as
root. The JC8012P4A1C is built with **ESP-IDF 6.1.1** (`/root/esp/esp-idf-6.1`) and the CrowPanel with 5.4.4
(`/root/esp/esp-idf`), so shared code has to compile with both. A change under `firmware/` is not done until it has built there, and
a change to what runs on a panel has been tried on a board plugged into that computer; say what was not.

## Shared UI helpers come from relay-ui.js (enforced)

Shared UI helpers come from `app/static/relay-ui.js` (`window.relayUI`: `can`, `api`, `client`, `el`, `say`,
`confirm`). Do not copy a helper into a module script; if core lacks one, add it to core. `tests/test_ui_contract.py`
enforces this, and its baseline of older copies (`tests/ui_contract_baseline.txt`) may only shrink. See
"Shared helpers for module scripts" in `docs/modules.md`.

## Shared styles come from components.css and tokens.css (enforced)

Operator and module pages use the components in `app/static/components.css` and the tokens in `app/static/tokens.css`;
no literal sizes or colours, no `<style>` in module templates and no CSS written from a script. A module's styles go
in its `static/*.css`, listed in `admin_styles` or `crew_styles`. `tests/test_style_contract.py` enforces this, and its
baseline (`tests/style_contract_baseline.txt`) may only go down; `tests/test_browser.py` checks the drawn sizes. See
"Shared styles for module pages" in `docs/modules.md` and the exceptions in `docs/ui-audit/standardization-spec.md`.

## Names, days and clock times come from relay-core

Compare names with `relay_core::text` (`same_name`, `fold`, `plain`); read days and clock times with
`relay_core::timewin`, where **days count from Sunday = 0**. See "Shared names, days and clock times" in
`docs/modules.md`.

## Tests wait on events and run real code (enforced)

Python tests do not add fixed sleeps (use `wait_for`/`await_for`), `unittest.mock` or `monkeypatch`, hand-written
swaps of a module's functions (`routes.fetch = fake`), timeouts above the harness's 5 seconds, or loops that catch
`AssertionError` and retry. `tests/test_honest_tests.py` enforces this with a per-file count in
`tests/honest_tests_baseline.txt` that may only go down. A use that is right is marked on its line with a reason, e.g.
`# allow-sleep: shows no second push arrives` (a sleep only shows that something does *not* happen; a mock or
patch only stands in for a seam a test cannot reach, such as the OS network stack).

The same test also holds `sleep(` in `native/**/tests` to a baseline: mark a right one with
`// allow-sleep: <reason>` on its line. A test of the server over HTTP is written against `tests/_live.py`, which
drives the running server; see "Tests drive the running server" in `docs/rust-server.md`.

## Python version

CI runs the tests on Python 3.15. The `.venv` that `.venv/bin/python` points to must be 3.11 or newer and have
`requirements.txt` installed; rebuild it if `.venv/bin/python -V` says 3.10.

## Run the whole suite before every push

CI runs every `tests/test_*.py` on three platforms, and a new route, setting or module action often breaks a test you
did not touch. Running only the tests for your area is not enough. Before each push:

```bash
.venv/bin/python tests/run_all.py
```

It runs the files several at a time and ends with a line per failing file; exit 0 means those files and clippy passed.
It does not run `cargo test`, so for a change under `native/` also run the tests in "Rust tests".
It also runs `cargo clippy --locked --all-targets --workspace -- -D warnings` in `native/` (one Cargo workspace for all the Rust,
`docs/rust-server.md`), because CI fails on any warning and the Rust tests alone do not lint; run the same command while you work on a crate.
It builds `relay-server` first, so Rust must be installed (rustup; on Linux also `libasound2-dev`).
`-k <part of a name>` narrows it while you work. CI also runs `node --test tests/js/*.test.mjs`, `cargo test` in
`native/` and in `desktop/src-tauri`, and the browser test (`tests/test_browser.py`, skipped locally without Playwright).

After changing a template on purpose, re-record the page renders and read the diff:
`RELAY_RECORD_PAGES=1 cargo nextest run -p relay-server --test pages` (from `native/`).

## Run the security scans before every push

CI's Security workflow runs the same scans you can run locally: bandit (Python), gitleaks (secrets), actionlint
and zizmor (workflows) and cargo-deny (Rust). `python tests/run_security.py --install` prints the install
commands; `--install-hook` runs them before every `git push`.

```bash
.venv/bin/python tests/run_security.py
```

A new bandit finding is fixed, or accepted after review with `--rebaseline` (say why in the pull request).
Workflow actions are pinned by commit SHA with a version comment (`pinact run` does it). CodeQL runs on GitHub
only; read its alerts on the pull request.

## Writing a test

A test is a script in `tests/` named `test_*.py`. Use the shared checks in `tests/_harness.py` (`eq`, `check`,
`done()`), wrap each part in `with section("..."):` so one exception does not hide the checks after it, poll with
`wait_for`/`await_for` instead of a fixed `sleep` when waiting for something to happen, and make folders with
`tmpdir()` so they are removed. A fixed sleep is right only to show that something does *not* happen.

## Rust tests (enforced where CI can, otherwise by this list)

Every change under `native/` keeps its tests current and uses the Rust tools, not only `cargo test`:

- **Test the change.** New behaviour gets an integration test in the crate's `tests/` (for the server, real sockets and
  real TLS, as `native/relay-server/tests/listeners.rs` does); a bug fix gets the test that would have caught it.
- **nextest.** Run tests with `cargo nextest run -p <crate>` from `native/` (`native/.config/nextest.toml`): one process per
  test, so a hung test is named and killed.
- **Properties.** Code that parses, decodes or decides from arbitrary input (paths, ids, names, routes) also gets a quickcheck
  property in `tests/properties.rs` that holds for any input.
- **Mutation testing.** After changing a port rule, parser or other decision logic, run
  `cargo mutants -p <crate> -j2 -f <crate>/src/<file>.rs` from `native/` (paths are workspace-relative; slow, one file at a time).
  A surviving mutant is a missing test: add it, or say in the pull request why the mutant is harmless.
- **Proptest.** Properties over inputs with structure (paths, ids) go in `tests/proptests.rs` with a grammar strategy; commit
  any `proptest-regressions/` file a failure writes.
- **Fuzzing (local only).** Code that reads untrusted bytes gets a target in `native/relay-server/fuzz/fuzz_targets/`; run it
  from `native/relay-server` with `cargo +nightly fuzz run <target> -- -max_total_time=60`. A crash is saved in
  `fuzz/artifacts/`: turn it into a normal test, fix the code, then delete the artifact.
- **Coverage.** `cargo llvm-cov nextest -p <crate> --summary-only` from `native/`; look at what your change left unreached.
- **Unused dependencies and unsafe.** `cargo machete` (unused dependencies) and `cargo geiger -p <crate>` (unsafe code, ours and
  our dependencies') before adding a dependency or any `unsafe`. Run `cargo +nightly miri test -p <crate>` on any crate that
  has `unsafe`.
- **Docs and API.** `cargo doc --no-deps -p <crate>` and `cargo deadlinks -p <crate>` when you change doc comments;
  `cargo public-api -p <crate>` (and `cargo semver-checks` once a crate is published) when you change a `pub` item.
- **On demand.** `cargo expand` (macro output), `cargo bloat --release` (what makes the binary big), `cargo flamegraph`
  (where the time goes), `cargo hack check --each-feature` (once a crate has feature flags).
- **Clippy.** `cargo clippy --locked --all-targets --workspace -- -D warnings`, as in "Run the whole suite". One lint set
  covers all the Rust: `[workspace.lints]` in `native/Cargo.toml` (`all` and `pedantic`, plus `unwrap_used`, the unsafe
  and clone lints, and `allow_attributes_without_reason`) with its settings in `native/clippy.toml`. A new crate adds
  `[lints] workspace = true`. Do not add a lint table of your own; allow a lint for one item with `#[allow(..., reason =
  "...")]`, and add a workspace-wide allow only with a comment saying why. `desktop/src-tauri` is a workspace of its own and
  keeps a copy of the table and of `clippy.toml`; `tests/test_clippy_lints.py` fails when the copies drift. Run
  `cargo clippy --locked --all-targets` there too when you change it.

CI runs `cargo test`, clippy, cargo-audit and cargo-deny. Locally, `tests/run_all.py` runs clippy and `tests/run_security.py`
runs cargo-deny; everything else here is run by
hand, so say in the pull request which you ran. Install the tools with `cargo install --locked <name>` (`flamegraph` for
cargo-flamegraph; `rustup toolchain install nightly` and `rustup +nightly component add miri rust-src` for fuzz and Miri). This Mac's cargo mirror may not resolve: add the replacement to `native/.cargo/config.toml` for the run (the committed file holds only linker flags) and never commit that part.
