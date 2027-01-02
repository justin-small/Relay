---
title: "The audio, video and protocol crate upgrade keeps the drift correction as it was, and a camera's SRT address asks for AES-GCM itself"
author: Justin
date: 2027-01-02
branch: chore/deps-1298
cost: { minutes: 13, tokens: 230351 }
id: l-908bc502
scope: repo
status: active
replaces: l-133daf13
src: agent
touches:
  - native/relay-diar/src/ffi.rs
  - native/relay-diar/src/lib.rs
  - native/relay-captions/src/offline/speakers.rs
  - native/modules/propresenter/src/songparse.rs
  - native/modules/cameras/src/ingest.rs
  - native/modules/cameras/tests/ingest/mod.rs
  - native/modules/cameras/tests/camera.rs
  - native/modules/propresenter/tests/songs.rs
  - docs/guide/src/64-video-checks.md
  - native/modules/cameras/src/feed.rs
---

## Decided
Issue 1298. Moved to the current major versions. Justin named srt-rs 0.5.1; its author publishes the same release on crates.io, so it comes from there and not from git.
The caller picks the SRT cipher and a camera set to the other one refuses, so AES-GCM is asked for in the camera's address (?cryptomode=2, libsrt's own name) and the older cipher stays the default. No new setting or page field.
The speaker helper says why it did not start on its own output, because its error output is thrown away to keep the engine's chatter out of the log.
## Tried and ruled out
Rubato's frame-slipping resampler for clock drift. Measured at 20, 100 and 3000 ppm in blocks of 256: signal to noise and distortion of 36 dB at 440 Hz and 19 dB at 3 kHz, against 113 and 63 dB for the cubic interpolator in use and about 125 dB for sinc. It costs about 43 ns a block against 464 and 1,696, but a block lasts 5.3 ms, so the saving does not matter.
Trying AES-GCM by itself after a refusal: a wrong passphrase looks the same, so every wrong one would be tried twice.
Lowering SRT's 12 MB send buffer: it is a limit on a queue that starts empty, and Relay never sends, so it costs nothing.
## Watch out
The new library loader's error text names only the call that failed ("dlopen failed"); the useful words are in its source, so print that.
A camera fake that refuses encrypted callers does not test Relay's own refusal: the fake has to accept them in the clear.
With the old SRT crate, a camera set to a 192 or 256-bit key was refused although the passphrase was right.
In the code: cameras ingest.rs srt(); relay-diar NOT_STARTED; relay-ndi and relay-diar ffi.rs reason(); relay-bus output.rs; propresenter songparse.rs MAX_UNPACKED.
