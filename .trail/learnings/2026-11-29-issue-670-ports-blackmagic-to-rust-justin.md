---
title: "Issue 670 ports Blackmagic to Rust, keeping what Python holds in core registries in config.json in the form Python moves from"
author: Justin
date: 2026-11-29
branch: main
cost: { minutes: 16, tokens: 533239 }
id: l-255c393c
scope: repo
status: active
src: agent
touches:
  - native/modules/blackmagic/src/settings.rs
  - native/modules/blackmagic/src/atem.rs
  - native/modules/blackmagic/src/service.rs
  - native/modules/blackmagic/src/routes.rs
  - native/modules/blackmagic/tests/wire.rs
  - native/modules/blackmagic/tests/live.rs
  - native/relay-core/src/caps.rs
  - docs/rust-server.md
  - app/modules/blackmagic/service.py
  - app/modules/blackmagic/routes.py
---

## Decided
Issue 670: the Blackmagic module is a crate (`native/modules/blackmagic`) that speaks the ATEM protocol over a `Host::net()` UDP socket and the HyperDeck and Videohub text protocols over a routed TCP stream, for the `blackmagic` class. The text protocols are `Wire` state machines (bytes in, text to send out), so they are tested with no socket. Settings are Python's, so config.json loads unchanged, and the admin page, scripts, styles and permissions stay Python's.
Python keeps a device's name, model, drawing and place on gear, notes on ports, cables as core cables and a Videohub's presets as core routes. The Rust server has none of those registries, so all of them stay in config.json in the legacy form Python already moves from (the same form it reads when its database is down). A Python app started on the same folder moves them over by itself. Core gained only the name `gear.blackmagic`.

## Tried and ruled out
Waiting for a gear, ports, cables and routes registry in Rust before porting: it would have held the port behind issues that are not this one.
Mocks: the fakes are a real UDP switcher (hello, state dump with the second packet first, acks, deaf on request) and real TCP decks and hubs.

## Watch out
Scaling the text link's ping for fast tests made the next ACK clear a NAK notice within milliseconds; only the deck's slot question is scaled, the ping stays 10 s.
Python's `clean_label` squeezes whitespace and then drops control characters, so it can leave two spaces or a name that is empty after a second clean; the Rust one keeps that, and the properties say so.
The page's route editor reads core routes by gear id, which is null here, so it shows nothing under the Rust server; the page's own routing table works.
In the code: native/modules/blackmagic, native/relay-core/src/caps.rs, docs/rust-server.md "Blackmagic (#670)".
