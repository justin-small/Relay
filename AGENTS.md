# Working in Relay

## Integrations are modules (enforced)

Every integration with another product (ProPresenter, Planning Center, consoles, mics, lighting, streams,
anything that talks to something outside Relay) **must be a module** in `app/modules/<id>/` that the
operator can switch on and off. Never add an integration to core (`app/*.py`, `app/templates/`,
`app/static/`), and never import a module from core. Read `docs/modules.md` before starting one.

`tests/test_modules.py` enforces this in CI on every pull request; run it before committing:

```bash
.venv/bin/python tests/test_modules.py
```

If it fails, fix the design; do not add the new file to `CORE_FILES` or `CORE_NETWORK` to make it pass
unless the file really is core, and say why in the pull request.

In the Rust server (`native/`), an integration is a crate `native/modules/<id>` named `relay-module-<id>`, and only `relay-server`
depends on it. Read `docs/rust-server.md`; `tests/test_rust_modules.py` enforces it the same way.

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

## Names, slugs, days and clock times come from text.py and timewin.py (enforced)

Compare names with `app/text.py` (`same_name`, `fold`, `plain`) and make slugs with its `slug`; read days and clock
times with `app/timewin.py`, where **days count from Sunday = 0** (`timewin.weekday(d)`, never `d.weekday()`).
`tests/test_shared_concepts.py` enforces this, and its baseline (`tests/shared_concepts_baseline.txt`) may only
shrink. See "Shared names, slugs, days and clock times" in `docs/modules.md`.

## Tests wait on events and run real code (enforced)

Python tests do not add fixed sleeps (use `wait_for`/`await_for`), `unittest.mock` or `monkeypatch`, hand-written
swaps of a module's functions (`routes.fetch = fake`), timeouts above the harness's 5 seconds, or loops that catch
`AssertionError` and retry. `tests/test_honest_tests.py` enforces this with a per-file count in
`tests/honest_tests_baseline.txt` that may only go down. A use that is right is marked on its line with a reason, e.g.
`# allow-sleep: shows no second push arrives` (a sleep only shows that something does *not* happen; a mock or
patch only stands in for a seam a test cannot reach, such as the OS network stack).

The same test holds two more counts to a baseline: no new FastAPI `TestClient` (it calls the app in process, so write
the test against `tests/_live.py`, which drives the running Rust server), and no `sleep(` in `native/**/tests` without
`// allow-sleep: <reason>` on its line. `tests/test_parity_live.py` calls every route both servers serve and fails when
their answers differ; see "Tests drive the running server" in `docs/rust-server.md`.

## Python version

CI and the release build run Python 3.15, and `requirements.txt` needs 3.11 or newer (Pillow 13). The `.venv` that
`.venv/bin/python` points to must be built on one of those and match `requirements.txt`; rebuild it if
`.venv/bin/python -V` says 3.10.

## Run the whole suite before every push

CI runs every `tests/test_*.py` plus `tests/smoke_test.py` on three platforms, and a new route, setting or module
action often breaks a test you did not touch (a new `/api/admin` route must be listed in `tests/test_auth.py`).
Running only the tests for your area is not enough. Before each push:

```bash
.venv/bin/python tests/run_all.py
```

It runs the files several at a time and ends with a line per failing file; exit 0 means those files and clippy passed.
It does not run `cargo test`, so for a change under `native/` also run the tests in "Rust tests".
It also runs `cargo clippy --locked --all-targets --workspace -- -D warnings` in `native/` (one Cargo workspace for all the Rust,
`docs/rust-server.md`), because CI fails on any warning and the Rust tests alone do not lint; run the same command while you work on a crate.
It first builds the Rust audio bus core (`tools/build_bus_wheel.py --if-stale`, the `relay_bus` wheel the app imports),
so Rust must be installed (rustup; on Linux also `libasound2-dev`).
`-k <part of a name>` narrows it while you work. CI also runs `node --test tests/js/*.test.mjs`, `cargo test` in
`desktop/src-tauri`, the browser test (`tests/test_browser.py`, skipped locally without Playwright), and fails
if coverage of `app/` drops below `fail_under` in `.coveragerc`.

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
- **Clippy.** `cargo clippy --locked --all-targets --workspace -- -D warnings`, as in "Run the whole suite".

CI runs `cargo test`, clippy, cargo-audit and cargo-deny. Locally, `tests/run_all.py` runs clippy and `tests/run_security.py`
runs cargo-deny; everything else here is run by
hand, so say in the pull request which you ran. Install the tools with `cargo install --locked <name>` (`flamegraph` for
cargo-flamegraph; `rustup toolchain install nightly` and `rustup +nightly component add miri rust-src` for fuzz and Miri). This Mac's cargo mirror may not resolve: add the replacement to `native/.cargo/config.toml` for the run (the committed file holds only linker flags) and never commit that part.
