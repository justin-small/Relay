---
title: "Windows differs from Mac on refused and loopback connections, which caused hidden test failures"
author: Justin
date: 2026-12-07
branch: windows-test-fixes
cost: { minutes: 3, tokens: 99631 }
id: l-ab7a6b10
scope: repo
status: active
src: agent
touches:
  - native/relay-links/src/parity.rs
  - native/relay-server/src/net/netsock.rs
  - native/relay-auth/tests/auth.rs
  - native/modules/unifi/src/service.rs
  - native/modules/propresenter/tests/lobby.rs
  - native/modules/dante/src/mdns.rs
  - native/modules/ndi/tests/render.rs
  - native/modules/unifi/tests/service.rs
  - native/modules/propresenter/src/view.rs
  - native/modules/propresenter/src/follower.rs
---

## Decided
Slow network checks run apart from the quick client list poll, so a check that gets no answer cannot delay it. A pretend device on the same computer is asked from the default socket, not from each network port.
## Tried and ruled out
The slow frame rate in the browser renderer tests on the Windows PC is not a code bug: the tests ask for 20 fps unless CI is set, and the PC over SSH reaches 15-19.
The "port 51325 is not free" message on that PC is the mock's pretend mixer failing to listen; Relay only connects out to that port.
## Watch out
On Windows a refused TCP connection to localhost takes about 2 seconds, and a socket bound to a network address cannot send to 127.0.0.1. CI had not reached the Windows Rust tests because clippy failed first.
In the code: native/modules/unifi/src/service.rs (follow_ups), native/modules/dante/src/mdns.rs (scan), native/modules/ndi/tests/render.rs (floor).
