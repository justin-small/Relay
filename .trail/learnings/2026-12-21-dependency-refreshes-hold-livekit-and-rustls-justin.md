---
title: Dependency refreshes hold LiveKit and rustls at their current versions
author: Justin
date: 2026-12-21
branch: chore/dependency-updates
cost: { minutes: 21, tokens: 106000 }
id: l-55c3dfdf
scope: repo
status: active
src: agent
touches:
  - requirements.txt
---

## Decided
On a routine lockfile refresh, leave the LiveKit crates and rustls where they are and update everything else.
## Tried and ruled out
A plain update of the whole lockfile (2026-12-20): the newer LiveKit sub-crates brought in two versions of its protocol crate and the livekit crate no longer compiled. The newer rustls deprecates the ring crypto provider Relay builds its client with, so the warnings-as-errors check failed.
## Watch out
Moving rustls forward means choosing another crypto provider first.
In the code: cargo update with the livekit*, libwebrtc, webrtc*, soxr* and rustls crates left out of the list; relay-core/src/http.rs; held at rustls 0.23.46 (native) and 0.23.48 (desktop).
