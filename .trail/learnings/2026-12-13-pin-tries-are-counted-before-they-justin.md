---
title: "PIN tries are counted before they are checked, and password-proven writes only apply over the password that was proven"
author: Justin
date: 2026-12-13
branch: signin-and-caption-fixes
cost: { minutes: 22, tokens: 127435 }
id: l-2798bd39
scope: repo
status: active
src: agent
touches:
  - app/static/admin.js
  - app/static/viewer.js
  - native/relay-auth/Cargo.toml
  - native/relay-auth/src/accounts.rs
  - native/relay-auth/tests/auth.rs
  - native/relay-core/src/hub.rs
  - native/relay-core/tests/hub.rs
  - tear/.gitignore
  - tear/Cargo.lock
  - tear/Cargo.toml
---

## Decided
Every PIN try claims one of the five before the slow hash check, so tries sent together cannot outrun the limit. A change made after proving a password is written only if that password is still stored, so an admin's reset made meanwhile wins. A caption segment that settles as nothing sends viewers an empty, unfinished frame.

## Tried and ruled out
Counting a try only after it failed: all tries in flight read the same PIN before any was counted.

## Watch out
Which tries are among the first five depends on scheduling, so a burst test needs far more than five wrong tries ahead of the right one. A full local run of the browser test can fail on the server's request limit; that is not from these changes.

In the code: native/relay-auth/src/accounts.rs (authenticate_pin, set_pin, change_own_password), native/relay-core/src/hub.rs (cleared_seq), tear/run.sh.
