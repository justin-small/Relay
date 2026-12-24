---
title: "A spare Relay takes over by itself; the router settles which side is cut off, and a shared address keeps every client working"
author: Justin
date: 2026-12-24
branch: main
cost: { minutes: 26, tokens: 62550 }
id: l-fb3851c7
scope: repo
status: active
replaces: l-ca0d6ff7
src: agent
touches:
  - native/relay-server/src/helperhub.rs
  - native/relay-server/src/launch.rs
  - native/relay-server/src/net/tls.rs
  - tests/test_service_unit.py
  - native/relay-server/fuzz/Cargo.toml
  - native/relay-audio/src/bus.rs
  - native/modules/audio_mixers/src/service.rs
---

## Decided
Issue 1136. Justin rejected the first design, in which a person starts the takeover: failover must be automatic and nobody may have to change anything by hand. Two computers alone cannot tell a dead main from a cut cable, so each also asks a witness (the router, or addresses the operator adds). The active one steps down after 4 s without the spare and without any witness; the spare takes over after 10 s, and only while a witness answers. A number that rises at each takeover settles two active ones that meet. Typed addresses keep working through a shared address that only the active one holds, and the spare's own ports pass connections on to it. Both share the panel key and the at-rest key, because modules keep sealed values inside the database that core cannot list and seal again.
The spare server's parsers were fuzzed, and its decision rules mutation-tested, in a small crate outside the repo that holds copies of the pure source files and stubs for the few constants they use. 204 mutants took 2 minutes there.

## Tried and ruled out
A takeover by a person: rejected by Justin. A shared network folder: the database's WAL mode does not work over one. DNS alone: most clients hold a typed address. Copying the database on a fixed 30 s clock: a sign-in just before a crash was lost, so a small database is copied each 5 s round. Letting a dead router alone stop the active one: it would stop a healthy Relay, so it only steps down while a spare could take over.
Fuzzing in the repo with the old ignored lock file: livekit does not compile with the versions it picks. With the workspace's lock file copied over it, everything compiles but the linker fails with "initializer pointer has no target" in the tract crates. Without the address sanitizer: not known, the disk filled up first.

## Watch out
If the two cannot reach each other but both reach the router, both are active until they meet; the lower term's edits are then set aside, not merged. "Ready" has to mean a copy of the other's data, not data a computer wrote itself earlier. The live test must not poll faster than the panel's rate limit. Not tried on two real computers yet, nor the shared address with administrator rights, nor Windows.

In the code: `docs/spare-server.md`, `native/relay-server/src/helperhub.rs`, `native/relay-server/src/launch.rs`, `native/relay-server/src/net/tls.rs`, and the folder native/relay-server/src/spare. The decisions are in its rules file; the spare_rules test runs a simulated pair. The hardware test is issue 1174.
A fuzz build of the whole server takes about 14 GB and can fill the disk, which then fails unrelated builds. Stubbed constants must match the real ones: a wrong guess for the sound card's name passed in the small crate and failed in the repo.

In the code: `native/relay-server/fuzz/Cargo.toml`, `native/relay-server/fuzz/fuzz_targets/spare.rs`, `native/relay-audio/src/bus.rs` (SOUND_CARD).
