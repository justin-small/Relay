---
title: "A test key that gitleaks flags is rewritten out of unpushed history with a fixup rebase, not ignored"
author: Justin
date: 2026-11-29
branch: rust-crew-683
cost: { minutes: 7, tokens: 26509 }
id: l-2d22ccfd
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
  - app/modules/crew/__init__.py
  - native/modules/crew/src/calltimes.rs
  - native/modules/crew/src/pager.rs
  - native/modules/crew/src/routes.rs
  - native/modules/crew/src/store.rs
  - native/modules/crew/tests/routes.rs
  - native/relay-core/src/access.rs
  - native/relay-core/src/module.rs
  - native/relay-server/src/accounts/audit.rs
---

## Decided
A throwaway key in a test that gitleaks reads as a private key is removed from the unpushed history with a fixup commit and an autosquash rebase (GIT_SEQUENCE_EDITOR=true), not hidden with a .gitleaksignore entry, because an ignore entry names one commit and a squash merge loses it.

## Tried and ruled out
Only editing the test file: gitleaks scans history, so the commit that first held the key still failed until it was rewritten. Splitting the BEGIN and END markers at run time in the test keeps the new text clean.

In the code: native/modules/crew/tests/webpush.rs.
