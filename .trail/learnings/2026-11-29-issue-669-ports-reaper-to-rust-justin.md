---
title: "Issue 669 ports REAPER to Rust on OSC over a routed UDP socket, with core capabilities for the stream, Start, schedule windows and stage messages"
author: Justin
date: 2026-11-29
branch: main
cost: { minutes: 17, tokens: 418053 }
id: l-8b675e0e
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/caps.rs
  - native/relay-server/src/app.rs
  - docs/rust-server.md
  - app/modules/reaper/__init__.py
  - app/modules/reaper/osc.py
  - app/modules/reaper/client.py
  - app/modules/reaper/service.py
  - app/modules/reaper/routes.py
  - tests/test_reaper.py
---

## Decided
Issue 669: the REAPER module is a crate (`native/modules/reaper`) that speaks OSC itself over a `Host::net()` UDP socket for the `reaper` class; `reaper-rs` was not used (it binds a C++ extension API Relay does not ship). Settings are Python's, so config.json loads unchanged, and the admin page, script, styles and permissions stay Python's.
Core gained `StreamBoard::on_air`, `core.schedule_open`, `core.stream_running`, the `alerts.message_sent` event, `UdpOptions::recv_buffer` (a refresh is about 3,000 messages; Python asked for 4 MB) and the names `reaper.recording`, `gear.reaper` and `tag.action.reaper`.
A computer's socket is opened in its own task, so a slow name lookup never holds the module's start.

## Tried and ruled out
Awaiting the socket open in `start`: a host name that does not resolve held the whole module (and a test's runtime) for the length of the lookup.
Mocks: the fake REAPER is a real UDP socket that answers as the stock pattern file does.

## Watch out
A fresh tokio `UdpSocket` refuses `try_send_to` until the driver has seen it; `open` awaits `writable()` once, or the first sends (track count, refresh) are silently lost.
The app's REAPER module and this one both bind the computer's listen port, so only the first to start holds it.
Board button presses, the REC pill, `Module.test` and `network_changed` have no Rust trait yet; `Service::board_press` is written and tested but not wired.
In the code: native/modules/reaper, native/relay-core/src/caps.rs, native/relay-server/src/app.rs, docs/rust-server.md "REAPER (#669)".
