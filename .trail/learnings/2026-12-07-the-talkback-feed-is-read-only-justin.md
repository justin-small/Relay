---
title: "The talkback feed is read only with the PIN, and speaker labels still wait for a backend that reports turns"
author: Justin
date: 2026-12-07
branch: talkback-viewer-pin-97
cost: { minutes: 1, tokens: 1273 }
id: l-3927809a
scope: repo
status: active
replaces: l-ecdabae9
src: agent
touches:
  - app/modules/talkback/static/talkback.js
  - app/modules/talkback/static/viewer.css
  - app/modules/talkback/static/viewer.js
  - app/modules/talkback/templates/talkback.html
  - app/modules/talkback/templates/viewer.html
  - app/static/tokens.css
  - desktop/src-tauri/Cargo.lock
  - docs/modules.md
  - docs/rust-server.md
  - native/Cargo.lock
---

## Decided
Issue 97 removed the operator's feed on/off switch: the feed answers only a reader who has given the talkback PIN, and no PIN means closed. It is on the viewer port on purpose. Speaker labels are unchanged from issue 95: no transcription backend reports turns yet, so lines have no speaker.

## Tried and ruled out
Keeping the switch beside the PIN: two ways to close the same feed. Checking the operator's sign-in inside the stream: the stream hook is synchronous.

## Watch out
Renaming or merging speakers must never lose or repeat a line; the ring restores id, order and text after a relabel.

In the code: native/modules/talkback/src/feed.rs, access.rs; the on_turn callback of SessionRequest in relay-core.
