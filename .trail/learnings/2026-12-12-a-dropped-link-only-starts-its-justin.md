---
title: "A dropped link only starts its reconnect waits over after ten seconds of staying up, and a reply has one deadline for the whole answer"
author: Justin
date: 2026-12-12
branch: fix-914-network-links
cost: { minutes: 14, tokens: 314939 }
id: l-601bab00
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/backoff.rs
  - native/relay-core/tests/backoff.rs
  - native/relay-captions/src/net.rs
  - native/modules/lighting/src/qlcplus.rs
  - native/modules/lighting/src/tlc.rs
  - native/modules/lighting/src/backend.rs
  - native/relay-links/src/serial.rs
  - native/relay-links/src/modbus.rs
  - native/modules/audio_mixers/src/drivers.rs
  - native/modules/tally_arbiter/src/listener.rs
---

## Decided
Issue 914. Reconnect pauses reset on uptime, not on a clean close: servers that accept and close at once were being retried every second, and some links never reset after one error. A reply wait is one time limit around the whole read loop plus a cap on skipped messages, because a limit per message never fires against a peer that keeps talking. MQTT handlers run on their own task behind a bounded queue and drop when it is full.

## Tried and ruled out
Disconnect-free handling of an endless console line (just clearing the buffer): nothing outside could tell, so the connection is dropped instead.

## Watch out
An MQTT handler has no longer finished by the time the next acknowledgement arrives; do not rely on that order.
The relay helper does not depend on the core crate, so it has its own copy of the reset rule.

In the code: relay_core::backoff (HEALTHY), relay_helper::client::pauses, Inbox in native/relay-links/src/mqtt.rs.
