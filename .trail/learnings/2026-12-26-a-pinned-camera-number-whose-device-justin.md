---
title: "A pinned camera number whose device is missing is left out of the tally, never shown as off, and expected streams are only compared, never acted on"
author: Justin
date: 2026-12-26
branch: work/issues-1222-1237
cost: { minutes: 24, tokens: 154280 }
id: l-f0372cc3
scope: repo
status: active
src: agent
touches:
  - native/modules/youtube/tests/expected.rs
  - native/modules/signage_web/tests/signage_web.rs
  - native/modules/tally_arbiter/src/proto.rs
  - native/modules/signalmap/src/patch.rs
  - native/modules/youtube/src/expected.rs
  - docs/guide/src/60-part-checks.md
  - tests/run_all.py
---

## Decided
Issues 1222 to 1237. A camera number pinned to a Tally Arbiter device disappears from the shared tally while that device is not listed. Why: "off" reads as "not on program", and the camera-move interlock would then allow moving a camera that may be live. Pinning is opt-in; unpinned numbers still follow the list.
A duplicate Dante name is counted as ambiguous with no channel chosen, and the operator settles it by writing name@device.
The expected YouTube stream is compared only with an encoder the operator paired, and anything missing or old is "not verified".

## Tried and ruled out
Reconciling the desk's patch with Dante: Relay sees the desk only as its last show file, so it cannot tell which side is out of date.
A mic pack check, video transcoding, wider NDI permissions and a music player selector: no evidence of need yet. A paper trial or a site asking for it comes first.

## Watch out
None of this was tried on real gear or live accounts.
The AI models picture in the visual tests depends on a live outside list, so it can fail with no change here.
In the code: native/modules/tally_arbiter/src/proto.rs (pinned), native/modules/signalmap/src/patch.rs (join), native/modules/youtube/src/expected.rs; picture panel/aimodels--text-speech.desktop.
