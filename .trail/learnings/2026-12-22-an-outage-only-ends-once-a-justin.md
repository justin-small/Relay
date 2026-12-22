---
title: "An outage only ends once a caption connection has stayed up, not when it is accepted"
author: Justin
date: 2026-12-22
branch: fix/1049-captions-recovery
cost: { minutes: 18, tokens: 335227 }
id: l-9479e71c
scope: repo
status: active
src: agent
touches:
  - native/relay-bus/crates/relay-bus/src/observe/status.rs
  - native/relay-bus/crates/relay-bus/src/engine.rs
  - native/relay-audio/src/bus.rs
  - native/relay-server/src/captions.rs
  - native/relay-captions/src/capture.rs
  - native/relay-captions/src/session.rs
  - native/relay-captions/src/translate.rs
  - native/relay-captions/src/recorder.rs
  - native/relay-captions/src/engine.rs
  - native/relay-server/src/settings_routes.rs
---

## Decided
Issue 1049. Both the reconnect wait and the offline fallback's outage clock use the shared uptime rule: a connection counts once it has stayed up. A session that is connected right now is still never failed over, however new it is, so a healthy link made just before the fallback limit is not abandoned.
## Tried and ruled out
Using "connected" alone (a provider that accepts and drops at once kept resetting both). Using "stayed up" alone for failover (it would move a few-seconds-old working session offline). Asking the audio bus for its full status every second to learn an input was lost: that call resets the Audio page's output buffer figures, so there is a small per-tap read instead.
## Watch out
In the code: Session::steady, Captions::watch_cloud, Engine::tap_health.
