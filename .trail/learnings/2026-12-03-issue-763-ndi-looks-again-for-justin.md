---
title: "Issue 763: NDI looks again for outputs because modules that offer pages start after it, and there was no slide source to port"
author: Justin
date: 2026-12-03
branch: rust-signage-763
cost: { minutes: 13, tokens: 219903 }
id: l-1794c306
scope: repo
status: active
src: agent
touches:
  - native/modules/ndi/src/outputs.rs
  - native/relay-core/src/screens.rs
---

## Decided
Signage keeps the list of its screens in memory for NDI, which asks without waiting, and NDI checks every 2 s for an output that is on but only now offered (or gone). It never retries one that failed. NDI starts before signage, so without this a saved signage output stayed off after a restart.
The server tells a module which port its listener opened through a core capability.

## Tried and ruled out
Making the page-output provider async: it ripples through NDI's status snapshot, which is synchronous.
Porting `signage.source.propresenter_slide` (the issue asked): nothing in Python ever provided it, it is only the docstring example. Announcement slides reach signage as media and a playlist.

## Watch out
Board widgets and the schedule "used by" list were already done when the issue still listed them: check the code before porting from an issue's list.
The takeover test failed on main since the boards change, unseen because the Rust job stopped at the NDI render tests (flaky frame rate in CI) before reaching signage.
A test in relay-server may not name a module crate; use a stand-in module.

In the code: native/modules/signage/src/outputs.rs, Outputs::stale in native/modules/ndi/src/outputs.rs, LISTENER_PORTS in native/relay-core/src/screens.rs.
