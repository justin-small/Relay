---
title: "Rolling back restores settings and routes but never secrets, and tally stays off the status view"
author: Justin
date: 2026-12-23
branch: main
cost: { minutes: 15, tokens: 517876 }
id: l-d1661aea
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/caps.rs
  - native/relay-server/src/netops_routes.rs
  - native/relay-show/src/netsnap.rs
  - native/modules/wireless_mics/src/service.rs
  - native/modules/wireless_mics/src/lib.rs
  - native/relay-server/src/app.rs
  - native/modules/obs/src/lib.rs
  - native/modules/obs/src/machine.rs
  - native/modules/audio_mixers/src/lib.rs
  - native/modules/audio_mixers/src/mirror.rs
---

## Decided
Issue 1152. Tally is not added to the status view. That view is about the stream (on air, health); tally is per camera and already has its own page, a panel view and a phone view.

Rolling back to a network snapshot restores module settings, module switches and routes only. Settings are merged three ways from what the public view showed, so passwords and keys are never overwritten.

## Tried and ruled out
Writing the stored public view straight back: it holds no secrets and only part of each setting, so it would wipe the rest.
Restoring network interface settings too: a wrong one cuts the operator off from the page that would undo it.

## Watch out
Snapshots saved before rollback existed hold nothing to restore and are refused. Not tried on real hardware.

In the code: native/relay-server/src/netops_routes.rs (snapshot_rollback), native/relay-show/src/netsnap.rs (merge).
