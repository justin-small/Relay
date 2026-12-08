---
title: "Recorded caption lines go to their own writer thread through a bounded queue that drops the newest line, not the oldest"
author: Justin
date: 2026-12-08
branch: fix-912-blocking-io
cost: { minutes: 13, tokens: 94727 }
id: l-596fa451
scope: repo
status: active
src: agent
touches:
  - native/modules/obs/src/routes.rs
  - native/modules/obs/src/service.rs
  - native/modules/obs/src/proto.rs
  - native/modules/unifi/src/service.rs
  - native/modules/crew/src/webpush.rs
  - native/relay-config/src/secretbox.rs
  - native/modules/intercom_remote/src/routes.rs
  - native/relay-captions/src/recorder.rs
---

## Decided
Issue 912. Captions only queue a line; the recorder's own thread writes it. A standard bounded channel is right here even though it was ruled out for the audio queue: audio must evict its oldest frame to stay live, a transcript only fills the queue when the disk has stopped answering, and keeping what is already queued in order matters more than the newest line.

Reading, listing and deleting recordings work from a snapshot, so no request holds the recorder lock while it touches the disk.

## Watch out
Anything that reads a run's lines must first wait for the queue, or it misses the last lines.

In the code: `Recorder::append`, `Library`, `settle` in native/relay-captions/src/recorder.rs.
