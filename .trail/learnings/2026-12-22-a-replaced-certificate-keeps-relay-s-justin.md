---
title: "A replaced certificate keeps Relay's private key, and phones and panels pin that key"
author: Justin
date: 2026-12-22
branch: main
cost: { minutes: 98, tokens: 1297402 }
id: l-86d11e65
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/net/tls.rs
  - native/relay-server/src/app.rs
  - native/relay-server/src/outside.rs
  - native/relay-server/src/gate.rs
  - native/relay-server/src/net/openfiles.rs
  - native/relay-server/Cargo.toml
  - native/relay-server/src/harden/limits.rs
  - native/relay-server/src/harden/reject.rs
  - native/relay-server/src/net/serve.rs
  - native/relay-server/src/net/mod.rs
---

## Decided
Issue 1052: a new LAN address or a renewal minted a new certificate and key, which locked out phones and panels. The key is now kept, and clients pin the SHA-256 of the public key alongside the certificate they first paired with; one paired before keeps working and learns the key while its certificate still matches. The pairing code is still made from the certificate fingerprint.
Issue 1052 follow-up: the logic for where the phone looks after a wrong certificate is tested with Node's own runner, standing in only for the native connection and the keychain. The real pinning was checked by hand in the iOS simulator against a private Relay: a new certificate on the same key keeps working, a new key shows the "certificate has changed" message.

## Tried and ruled out
Adding the key pin to the phone invite link: the app already installed rejects a link with a parameter it does not know, so the app learns the key after sign-in instead.
An unsigned simulator build for the hand check: use a normally signed one, or the app cannot keep its session. Adding a test framework to the app: not needed.

## Watch out
A client learns the key only by connecting while its old certificate is still served. The native app code that checks the key pin was not run on a phone when this was written.

In the code: native/relay-server/src/net/tls.rs, apps/mobile/src/data/relay.ts (pinOf), firmware/relay-display/main/paging_format.h (relay_pin).
The app's data layer is run by Node with types only stripped, so TypeScript that needs transforming (constructor parameter properties, enums) breaks that test. Android and a physical phone were not tried.

In the code: tests/js/phone_elsewhere.test.mjs, apps/mobile/src/data/relay.ts. Hand check: start a server with tests/_live.py Live, delete admin.crt (and admin.key for a new key), restart it.
