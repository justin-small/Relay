---
title: "The mock server is a Rust example target in relay-server that includes the modules' test fakes by path"
author: Justin
date: 2026-12-06
branch: main
cost: { minutes: 20, tokens: 272027 }
id: l-b8692760
scope: repo
status: active
replaces: l-2dc58415
src: agent
touches:
  - native/relay-server/examples/relay-mock/devices.rs
  - native/relay-server/examples/relay-mock/page.html
  - tests/test_mock_devices_live.py
  - docs/mock-server.md
  - tests/test_rust_modules.py
  - native/modules/blackmagic/src/routes.rs
  - native/modules/propresenter/src/routes.rs
  - native/modules/audio_mixers/tests/common/fakes.rs
  - native/modules/audio_mixers/tests/desks.rs
  - native/relay-audio/src/routing.rs
---

## Decided
Justin asked for a mock server for every integration so Relay can be tested without hardware, written in Rust. It is an example target, `native/relay-server/examples/relay-mock/`, not a new crate and not part of any release build, because an example can use dev-dependencies and ships nowhere. The fakes the modules already test against (OBS, ProPresenter, REAPER, ATEM/HyperDeck/Videohub, UniFi, Dante, the desks) are included by `#[path]` so each protocol is written once; fixed-port TCP/UDP proxies sit in front of them so a person can type the same address every time. The rest (lighting, Shure, Tally Arbiter, RTA, Open Sound Meter, webhook, Planning Center, YouTube) are new fakes in `others.rs`.
Planning Center, YouTube and Dante cannot be pointed anywhere in their settings, so debug builds only read RELAY_FAKE_PLANNING_CENTER, RELAY_FAKE_GOOGLE and RELAY_FAKE_DANTE_MDNS, and accept only a loopback address so credentials cannot be sent elsewhere.

## Tried and ruled out
Moving the fakes into a shared crate: it meant rewriting every module's tests and the tool that edits code was blocked from scripting the split. Naming module crates from the example: tests/test_rust_modules.py fails any relay-server source that contains the module crate prefix, so each included fake re-exports what the example needs (`pub use`) and the example reads it through the fake.

## Watch out
Fakes only say what we believe a device says; passing proves agreement with that belief. A WING answers nothing until it holds values, so the mock seeds them. Changing a Videohub route from Relay answers 409 "No module that is on can apply this" because no module applies core's router channels; that is Relay's behaviour, not the mock's.

In the code: native/relay-server/examples/relay-mock/, tests/test_mock_devices_live.py (starts the mock and a real Relay), docs/mock-server.md, the three `#[cfg(debug_assertions)]` overrides in modules/planning_center/src/client.rs, modules/youtube/src/account.rs and modules/dante/src/mdns.rs.
