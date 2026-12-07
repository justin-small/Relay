---
title: Intercom access changes and sign-outs do not reach every phone yet
author: Justin
date: 2026-12-07
branch: talkback-chat-channel-716
cost: { minutes: 4, tokens: 447567 }
id: l-3948bb01
scope: repo
status: active
src: agent
touches:
  - native/modules/intercom_remote/src/remote.rs
  - native/modules/intercom/src/lib.rs
  - native/relay-server/src/accounts/signin.rs
  - app/modules/intercom/static/crew.js
  - app/modules/intercom_remote/static/phone.js
  - native/modules/intercom/src/routes.rs
  - native/modules/intercom/src/presence.rs
  - native/modules/intercom/src/arbiter.rs
  - native/modules/intercom_remote/src/media.rs
  - native/modules/intercom_remote/src/lib.rs
---

## Decided
Nothing changed in the code. An audit on 2026-12-07 found these by reading it; none was reproduced or fixed.
The remote intercom does not react to membership changes, so a remote phone keeps the channel audio it already pulled.
Signing out of Relay does not touch the intercom's device credential, and the remote page's sign out only forgets it in the browser.
The crew page makes a new credential after an admin signs its phone out, if its Relay session is still live.
Audit of 2026-12-07: speaker labels, rename and merge, the saved roster and voice matching are all built and tested, but nothing in the server ever reports a speaker turn, so none of it runs in a real service. Per issue 495 this waits for Scribe v3 Live to be listed on Vercel (Scribe v2 Realtime has no live diarization). Issue 495 is closed and no open issue was found tracking the switch.

In the code: `open` in native/relay-server/src/modcaps.rs uses `on_delta`, `on_final` and `on_audio` of `SessionRequest` and never `on_turn`. Talkback's tests call `on_turn` from a fake session.

## Watch out
Local phones do follow membership changes, so testing with a local phone will not show the remote gap.
Check whether these are still true before relying on this.

In the code: native/modules/intercom_remote/src/remote.rs (cf.pull, cf.push), native/modules/intercom/src/lib.rs (MEMBER_CHANGED),
native/relay-server/src/accounts/signin.rs (admin_logout), app/modules/intercom/static/crew.js (close code 4403),
app/modules/intercom_remote/static/phone.js (sign out).
Passing Talkback speaker tests do not show the feature works end to end. Voice matching also needs the operator to install a model, and its threshold was not measured on comms-quality audio.

## Tried and ruled out
Treating the unticked "Done when" boxes on closed Talkback issues as unfinished work: the boxes are unticked on all of them, including work that is plainly done.
