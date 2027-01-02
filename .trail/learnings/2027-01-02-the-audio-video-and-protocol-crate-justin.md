---
title: "The audio, video and protocol crate upgrade keeps the drift correction as it was, and prints the system's own reason when NDI will not load"
author: Justin
date: 2027-01-02
branch: chore/deps-1298
cost: { minutes: 24, tokens: 19102 }
id: l-133daf13
scope: repo
status: active
src: agent
touches:
  - native/relay-bus/crates/relay-bus/src/resamp.rs
  - native/modules/ndi/src/render.rs
  - native/modules/ndi/src/testpatterns.rs
  - native/relay-ndi/crates/relay-ndi/src/ffi.rs
  - native/modules/propresenter/src/songparse.rs
  - native/modules/propresenter/tests/songs.rs
  - native/modules/cameras/tests/ingest/mod.rs
  - native/modules/cameras/tests/camera.rs
  - native/relay-bus/crates/relay-bus/tests/inject.rs
  - native/relay-diar/src/ffi.rs
---

## Decided
Issue 1298. Moved to the current major versions. Used new features only where they fix or shorten something: one call resamples a whole clip, and the PDF reader's size limits cap what a page unpacks to. Justin named srt-rs 0.5.1; its author publishes the same release on crates.io, so it comes from there and not from git.
## Tried and ruled out
Rubato's new frame-slipping resampler for clock drift: the bus already uses a cheap cubic interpolator per lane, which changes the sound less. SRT's authenticated encryption (AES-GCM): the caller has to choose it, so it would need a camera setting nobody has asked for.
## Watch out
The new library loader's error text names only the call that failed ("dlopen failed"); the useful words are in its source, so print that.
With the old SRT crate, a camera set to a 192 or 256-bit key was refused although the passphrase was right.
In the code: relay-ndi ffi.rs reason(); relay-bus resamp.rs; propresenter songparse.rs MAX_UNPACKED; cameras tests/camera.rs key length test.
