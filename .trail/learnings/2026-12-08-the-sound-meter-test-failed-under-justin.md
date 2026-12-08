---
title: The sound meter test failed under load because the test network ignored port reuse
author: Justin
date: 2026-12-08
branch: perf/ndi-920
cost: { minutes: 16, tokens: 46328 }
id: l-dc9b9e9a
scope: repo
status: active
replaces: l-c07dfb08
src: agent
touches:
  - native/relay-core/src/net.rs
  - native/relay-core/Cargo.toml
  - native/relay-core/tests/net.rs
  - native/modules/wireless_mics/src/settings.rs
  - native/modules/wireless_mics/tests/properties.rs
  - tests/test_mock_devices_live.py
  - native/modules/open_sound_meter/tests/open_sound_meter.rs
  - native/modules/open_sound_meter/src/service.rs
  - native/relay-server/src/net/netsock.rs
---

## Decided
The unrouted network honours the UDP reuse option as the server's router does, so a listener can rebind before its aborted receive task has dropped the old socket.
In the code: native/relay-core/src/net.rs (Unrouted::udp), test native/relay-core/tests/net.rs. The failing test was a_real_udp_packet_reaches_the_meters.

## Tried and ruled out
Calling it pre-existing and flaky because it passed alone: it was a real race that only load exposed.

## Watch out
tests/test_mock_devices_live.py ("Relay talks to the fake tlc/qlcplus") still fails now and then; its cause is not known.
