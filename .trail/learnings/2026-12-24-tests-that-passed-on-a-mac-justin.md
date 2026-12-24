---
title: "Tests that passed on a Mac failed on CI because of the hour, Linux port sharing and waiting for too little"
author: Justin
date: 2026-12-24
branch: ci/faster-green
id: l-76e6899e
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/app.rs
  - native/relay-server/src/launch.rs
  - native/relay-server/src/spare/copy.rs
---

## Decided
Fix the tests, not the product. A fake Planning Center reports a time zone where it is about noon, because the fake plan
starts soon after the clock and the follower takes only the current day's plan. A test waits for the exact state it
goes on to use.
A server that stops being in charge closes its database before the next run of the same process starts. On Windows an open file cannot be renamed, so after a planned switch the new spare could never take in the other copy, and never became ready to take over.

## Tried and ruled out
Reading the failures as slow runners: the Planning Center ones depend on the time of day (UTC runners late in the
evening). The DMX one is Linux: a second receiver on the sACN port stops the listener opening, because Linux wants both
sockets to ask to share the port.
Relying on each run having its own async runtime to drop everything: the database pool stayed open (thirteen open handles on the database files, seen on a Mac, where renaming works anyway and hides it).

## Watch out
In the code: modules/planning_center/tests/audit.rs (midday_zone), modules/dmx/tests/dmx.rs, modules/obs/tests/obs.rs,
modules/audio_mixers/tests/desks.rs.
Anything else that keeps a file open across the in-process restart will break failover on Windows only.
In the code: App::close_database, called from Running::stop (native/relay-server/src/launch.rs).
