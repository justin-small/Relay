---
title: "The talkback reading page is public on the viewer port behind one shared PIN, with no core change and no word filter"
author: Justin
date: 2026-12-07
branch: talkback-viewer-pin-97
cost: { minutes: 18, tokens: 451303 }
id: l-a5b8d493
scope: repo
status: active
src: agent
touches:
  - native/modules/talkback/src/access.rs
  - native/modules/talkback/src/viewer.rs
  - app/modules/talkback/templates/viewer.html
  - app/modules/talkback/static/viewer.css
  - app/modules/talkback/static/viewer.js
  - native/modules/talkback/Cargo.toml
  - native/modules/talkback/src/settings.rs
  - native/modules/talkback/src/service.rs
  - native/modules/talkback/src/feed.rs
  - native/modules/talkback/src/lib.rs
---

## Decided
Issue 97. A module serves a public viewer-port page just by listing the path in its route prefixes, so no core seam was needed. One shared PIN of 6 to 12 digits replaces the earlier feed on/off switch; no PIN means the page is off. The PIN is posted and swapped for a short-lived cookie that the stream itself checks. The caption word filter is not applied, because the readers are crew behind a PIN.

## Tried and ruled out
Dropping one person's access: with a shared PIN there is nothing to revoke per person, so changing the PIN drops everyone. Per-lane access waits for issue 843.

## Watch out
The viewer port is plain HTTP and remote access tunnels point at it, so the PIN only keeps out casual viewers. The shared rate limit means someone guessing can lock others out for five minutes. Tokens are in memory, so a restart signs everyone out.

In the code: native/modules/talkback/src/access.rs and viewer.rs; "The reading page (#97)" in docs/rust-server.md; "Public pages on the viewer port" in docs/modules.md.
