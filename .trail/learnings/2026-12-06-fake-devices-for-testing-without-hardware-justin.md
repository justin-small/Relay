---
title: "Fake devices for testing without hardware exist only inside tests, and cloud addresses cannot be redirected at runtime"
author: Justin
date: 2026-12-06
branch: main
cost: { minutes: 1, tokens: 1314 }
id: l-2dc58415
scope: repo
status: active
src: agent
touches:
  - native/modules/audio_mixers/tests/common/fakes.rs
---

## Decided
Nothing is decided: a standalone dev-only mock program was proposed to Justin, because the existing fakes only run inside cargo test on random ports and so cannot stand in for hardware next to a running Relay. Do not treat it as agreed.

In the code:
- Reusable fakes: native/modules/{blackmagic,dante,lighting,obs,propresenter,reaper,unifi,youtube}/tests/fake/mod.rs and native/modules/audio_mixers/tests/common/fakes.rs. Some (OBS for one) share a file with the module's test rig, so they must be split before reuse, because the rig depends on the module crate.
- Smaller fakes are inline in other test files (planning_center, wireless_mics, tally_arbiter, prodmesh_rta, intercom, remote_access, alert_events).

## Watch out
Running Relay against fakes is not only a matter of settings for cloud services, because Planning Center's address is a constant (BASE_URL in its client.rs) and YouTube's endpoints come from a default in account.rs; no environment override was found. Any override added must be impossible in release builds, because real credentials would be sent to it.
