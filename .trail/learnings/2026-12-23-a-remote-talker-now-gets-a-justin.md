---
title: "A remote talker now gets a return without their own voice, chosen by Relay, so phones needed no change"
author: Justin
date: 2026-12-23
branch: feat/remote-mix-minus
cost: { minutes: 2, tokens: 57887 }
id: l-fcdc4350
scope: repo
status: active
src: agent
touches:
  - native/modules/intercom_remote/src/mixbus.rs
  - native/modules/intercom_remote/src/remote.rs
---

## Decided
Issue 1141 reverses the 2026-11-15 choice of one mix per channel for everybody: a remote phone that talks on a channel it hears pulls one track, ph<conn> (MixBus::open_phone), and listeners keep ch<id>. Relay picks the tracks a phone pulls and phones never name them, so app builds already installed get the new return too. MAX_PHONES is 12 because a relay-bus lane feeds at most 16 outputs and taps.

## Watch out
Only stand-ins and the real mixer were tested, not Cloudflare or phones. Each talking phone costs one more push to Cloudflare through relay-cloud's per-install call limit, and the bridge never stops the outgoing transceivers it has closed.
