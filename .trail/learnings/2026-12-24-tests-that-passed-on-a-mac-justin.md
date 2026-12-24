---
title: "Tests that passed on a Mac failed on CI because of the hour, Linux port sharing and waiting for too little"
author: Justin
date: 2026-12-24
branch: ci/faster-green
id: l-76e6899e
scope: repo
status: active
src: agent
---

## Decided
Fix the tests, not the product. A fake Planning Center reports a time zone where it is about noon, because the fake plan
starts soon after the clock and the follower takes only the current day's plan. A test waits for the exact state it
goes on to use.

## Tried and ruled out
Reading the failures as slow runners: the Planning Center ones depend on the time of day (UTC runners late in the
evening). The DMX one is Linux: a second receiver on the sACN port stops the listener opening, because Linux wants both
sockets to ask to share the port.

## Watch out
In the code: modules/planning_center/tests/audit.rs (midday_zone), modules/dmx/tests/dmx.rs, modules/obs/tests/obs.rs,
modules/audio_mixers/tests/desks.rs.
