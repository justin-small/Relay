---
title: "Slow network calls happen outside shared locks, except where the step must be exclusive"
author: Justin
date: 2026-12-12
branch: reliability-916
cost: { minutes: 13, tokens: 455416 }
id: l-a7a68fb9
scope: repo
status: active
src: agent
touches:
  - native/modules/unifi/src/history.rs
  - native/modules/signage/src/media.rs
  - native/modules/signage/src/store.rs
  - native/modules/signage/src/routes.rs
  - native/relay-server/src/dbbackup.rs
  - native/relay-auth/src/accounts.rs
  - native/relay-server/src/accounts/setup.rs
  - native/relay-helper/src/propresenter.rs
  - native/modules/crew/src/resources.rs
  - native/modules/intercom/src/presence.rs
---

## Decided
Issue 916: a lock that other requests wait on is not held across a network or rate-limit wait. Remote access check-ins call the cloud unlocked, then lock and check the settings and secret are still the same before applying the answer. Enroll and release still hold the lock across their cloud calls on purpose: two of them at once must not interleave.

Signage thumbnails are served with the type read from their bytes, not transcoded, so a file named .webp on disk may hold a JPEG.

## Tried and ruled out
Releasing the lock in enroll and release too: they create and destroy the enrolment, so they have to be exclusive.

## Watch out
Do not "finish the job" on enroll and release, and do not trust a thumbnail's file extension.

In the code: native/modules/remote_access/src/service.rs (check_in), native/modules/signage/src/routes.rs (thumb_type).
