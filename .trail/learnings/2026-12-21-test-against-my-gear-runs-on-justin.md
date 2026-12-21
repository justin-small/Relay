---
title: Test against my gear runs on its own connection and keeps the first and latest messages of each direction
author: Justin
date: 2026-12-21
branch: feat/mock-hardware
cost: { minutes: 42, tokens: 622820 }
id: l-02552619
scope: repo
status: active
src: agent
touches:
  - docs/mock-server.md
  - native/modules/audio_mixers/tests/common/fakes.rs
  - native/relay-server/examples/relay-mock/device.rs
  - native/relay-server/examples/relay-mock/devices.rs
  - native/relay-server/examples/relay-mock/others.rs
  - tests/test_mock_devices_live.py
  - native/relay-core/src/bench.rs
  - native/modules/audio_mixers/src/drivers.rs
  - native/modules/audio_mixers/src/bench.rs
  - native/relay-core/src/lib.rs
---

## Decided
The guided hardware check (#936) lives in each module, with the report types, trace buffer and address scrubbing in core. It opens its own connection with its own state, so the device Relay is following is not touched. Names are dropped structurally per protocol, then addresses are scrubbed as a backstop.
2026-12-21 (issue #967): Relay was left unchanged after two failures against outside emulators, because the fault was in the emulator each time.
2026-12-21: Relay now takes the address inside the requested ONVIF service section, because some devices list every service whatever was asked and the device's own comes first.

## Tried and ruled out
One trace buffer keeping the newest messages: a desk is asked hundreds of questions on connect, which pushed every answer out, so the trace held only what Relay sent. Each direction now keeps its own first and latest messages within a fixed memory bound.
- HyperDeck silent on connect: the library waits for a blank line after a command with parameters when several lines arrive together. Real decks end it at the line. Patched in our launcher, not in Relay.
- Simulated camera video "could not be read": it repeats an RTP sequence number, which the RTSP library rejects. ffmpeg tolerates that, so ffmpeg playing a stream does not prove Relay should.
- macOS sandbox-exec rules on inbound traffic: a local-address rule lets the whole network in to a listener on all interfaces, and a remote-address rule stops it listening at all.

## Watch out
Not tried on real hardware: a desk that accepts only one control connection would fail at Connect. A new message type that carries a name has to be redacted in that module's renderer.
In the code: relay-core/src/bench.rs, modules/*/src/bench.rs, relayUI.bench.
- Fence them with macOS sandbox-exec. A network allow rule written on the local address also lets all outbound traffic through; allow outbound by remote localhost only and confirm with curl that the internet fails.
- Node inside that fence also needs read access to each parent folder's package.json.
- In the code: tools/emulators.py, tools/emulator_hyperdeck.js, docs/mock-server.md.
- Two of the outside camera simulators listen on every interface, one with a default password: run them only on a trusted network.
- In the code: native/modules/cameras/src/onvif.rs, tools/emulators.py, docs/mock-server.md.
