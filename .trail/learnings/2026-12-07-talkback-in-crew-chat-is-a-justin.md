---
title: "Talkback in crew chat is a live read-only view that stores nothing, and Talkback alone decides who reads it"
author: Justin
date: 2026-12-07
branch: talkback-chat-channel-716
cost: { minutes: 20, tokens: 221823 }
id: l-63dde519
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/caps.rs
  - native/modules/talkback/src/service.rs
  - native/modules/talkback/src/member.rs
  - native/modules/crew/src/routes.rs
  - app/modules/crew/static/chat.js
  - docs/rust-server.md
  - docs/modules.md
  - native/relay-server/tests/talkback_chat.rs
  - tests/test_browser.py
  - native/modules/talkback/src/feed.rs
---

## Decided
Issue 716: one read-only chat channel per lane the account is a member of. Chat gets it from two new members of the talkback.lines capability (lanes for an account, and the lane's feed as the HTTP response), so membership, revocation and Last-Event-ID catch-up are the member feed's own. Retention is not broadened: no chat history, posting or push; only Talkback's in-memory lines.

## Tried and ruled out
Having chat read the capability's recent/subscribe and filter: they carry every lane, and chat would need its own copy of membership and sign-out rules.

## Watch out
`trail check` reads the account-id membership calls as bringing back the ruled-out per-person PIN; it is not, this uses account membership. The server's start route starts every lane, so a fake transcription in a two-lane test must start one lane.

In the code: native/relay-core/src/caps.rs (TalkbackLines), native/modules/talkback/src/member.rs, native/modules/crew/src/routes.rs, native/relay-server/tests/talkback_chat.rs.
