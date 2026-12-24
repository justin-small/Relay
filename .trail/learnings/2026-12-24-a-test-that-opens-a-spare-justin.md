---
title: "A test that opens a spare must set its own database folder first, or it moves the installed Relay's database away"
author: Justin
date: 2026-12-24
branch: main
cost: { minutes: 118, tokens: 1859498 }
id: l-0d66eb2f
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/spare/serial.rs
  - native/relay-server/src/net/netroute.rs
  - native/relay-server/src/network_routes.rs
  - app/static/network.js
  - native/relay-server/src/spare/state.rs
  - native/relay-server/src/spare/pair.rs
  - native/relay-server/src/spare/peer.rs
  - native/relay-server/src/spare/files.rs
  - native/relay-server/src/spare/standby.rs
  - native/relay-server/src/spare/copy.rs
---

## Decided
Every test that makes a spare forget its pairing first points Relay's state, database and certificate folders at a temporary folder. The folder given to the spare only covers its own files: the database is found separately, from the environment or the installed Relay's default place.
Stopping the whole server closes the database pool itself, after the modules have stopped, with a short time limit. The change from an ordinary Relay to a spare happens inside one running program, and whatever still holds the pool keeps the file open into the next run. Windows refuses to move an open file, so the copy from the main computer failed at every round with "used by another process", shown to the operator as "check that the disk is not full".
The mock's two sound desks with high ports take another port when their own is refused, and the test types in the one the mock shows. Browser tests start Chromium without the display variables. The browser test's feed section checks the refusal when the NDI runtime is missing, since no feed can be made without it.

## Tried and ruled out
Giving the spare a temporary settings folder and nothing else. The database of the Relay installed on the developer's computer was moved into that folder and deleted with it when the test ended.
Relying on the old run's runtime being dropped to close everything: it was not enough on Windows. Which part kept the pool alive was not traced.
Closing the program that holds the desk's port: there was none. Windows reserves blocks of high ports for its virtual networks, and the blocks change between restarts. Blaming load or graphics for the hung sign-in: a plain page stopped drawing too, with every graphics option, and only leaving out the display variables cured it.

## Watch out
The product code still finds the database this way, so a new test without these settings does the same damage. The file cannot be recovered afterwards except from Relay's own encrypted backups.

In the code: `Spare::open` with `forget` set calls `set_aside_all` in native/relay-server/src/spare/copy.rs, which uses `app::database_path()` (`RELAY_DATABASE`, else the state folder). `state_root()` in native/relay-server/tests/spare_link.rs sets `RELAY_HOME`, `RELAY_CONFIG`, `RELAY_DATABASE`, `RELAY_CERT_DIR` and `RELAY_KEY_STORE`.
macOS and Linux move an open file without complaint, so the pair test passes there with the fault in place; only the Windows run shows it. The commits that brought the spare were pushed without CI, so nobody saw it.

In the code: `Running::stop` in native/relay-server/src/launch.rs; `install_database` in native/relay-server/src/spare/copy.rs; tests/test_spare_live.py. It was os error 32.
Do not run the mock test in WSL and on Windows at once: WSL's ports are forwarded to Windows, so the second one finds the WING's port taken.

In the code: Link::tcp_near in native/relay-server/examples/relay-mock/link.rs; no_display in tests/_harness.py; `netsh int ipv4 show excludedportrange tcp` lists the blocks (51325 was in one).
