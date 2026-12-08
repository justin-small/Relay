---
title: "A browser's intercom sign-in follows its Relay session, and removing remote audio has to be done in Cloudflare"
author: Justin
date: 2026-12-08
branch: intercom-fixes-862-874
cost: { minutes: 23, tokens: 380046 }
id: l-be363317
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/caps.rs
  - native/relay-core/src/access.rs
  - native/relay-core/src/module.rs
  - native/relay-core/src/remote.rs
  - native/relay-auth/src/sessions.rs
  - native/relay-server/src/modulehost.rs
  - native/relay-server/src/accounts/mod.rs
  - native/relay-server/src/accounts/signin.rs
  - app/modules/intercom/migrations/0006_browser_session.sql
  - native/modules/intercom/src/store.rs
---

## Decided
Issues 862, 863, 866. Each phone credential remembers the Relay session it was last used from; signing out announces that session and the intercom revokes those phones. A socket from a different signed-in user revokes the credential. A phone somebody chose to sign out is closed with 4403 (stay off until asked); expiry, sign-out of the browser or another user gets 4401 (make a new one).
Remote channel removal force-closes the pulled track's mid; if that fails the phone is hung up on. Adding a channel is the phone's job: it reconnects its audio.
## Tried and ruled out
Ending the Cloudflare session through Relay's cloud: its DELETE only forgets the session row, media keeps flowing.
Revoking all of a user's phones on any sign-out: signing out a laptop would cut the phone in their pocket.
## Watch out
Not tried against real Cloudflare or real phones. trail check flags presence changes against the Dec 5 "phones connected but heard nothing" learning on shared words only.
In the code: native/modules/intercom/src/presence.rs, devices.rs (revoked_by_browser), native/modules/intercom_remote/src/remote.rs stop_hearing, caps::SESSION_ENDED; node page tests in tests/js/intercom_page.mjs.
