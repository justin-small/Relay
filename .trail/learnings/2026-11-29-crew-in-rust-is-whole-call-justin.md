---
title: "Crew in Rust is whole: call times, push on ring, chat, pages and booth-off, behind RELAY_RUST_CREW with the Python pager standing down"
author: Justin
date: 2026-11-29
branch: rust-crew-683
cost: { minutes: 21, tokens: 721799 }
id: l-a66aa278
scope: repo
status: active
replaces: l-2dbb88f0
src: agent
touches:
  - app/modules/crew/__init__.py
  - native/modules/crew/src/calltimes.rs
  - native/modules/crew/src/pager.rs
  - native/modules/crew/src/routes.rs
  - native/modules/crew/src/store.rs
  - native/modules/crew/tests/routes.rs
  - native/relay-core/src/access.rs
  - native/relay-core/src/module.rs
  - native/relay-server/src/accounts/audit.rs
  - native/relay-server/src/modulehost.rs
---

## Decided
Crew's call times, notifications and chat are all in the Rust module now, and it stays behind RELAY_RUST_CREW while the Python app can still run: when that variable is set the Python crew module leaves its pager off, so a call time or a push is never sent twice. Web push is on ring (ECDSA P-256 signing, ECDH, HKDF, AES-128-GCM), not a new crypto crate, because ring is already in the build and the lockfile and reads the PKCS#8 key Python wrote; the encrypted body is checked byte for byte against Python's for the same keys.
Booth-off and the No sound walk ask the app (GET /api/internal/front/capture) while the caption engine is still Python. Core gained a pages capability (sign-in gate, templates), a secrets capability, user_can, rename_user, audit_search, a sign-out event and a presence capability that a UniFi port will provide.

## Tried and ruled out
Adding p256 and ecdsa crates: not in the offline cargo cache and not needed. A mock for the push services: the sender is a function the test replaces, because the network stack is the one seam a test cannot reach; the key, the encryption and the schedule run for real.

## Watch out
A push that is late still goes out for up to three minutes after sending (the window is on the row's age, as in Python), so a restart does not drop one that is still buzzing.
The crew page's first-name greeting and tab bar come from templates the module does not own: the server renders them with minijinja, and tests/crew_pages.rs in relay-server renders the real crew templates.
In the code: native/modules/crew, native/relay-server/src/modulehost.rs, native/relay-core/src/caps.rs, docs/rust-server.md "Crew (#683)".
