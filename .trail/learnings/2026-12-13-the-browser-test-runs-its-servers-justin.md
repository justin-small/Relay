---
title: "The browser test runs its servers with roomier request limits, because it loads the panel faster than a person and tripped them at random"
author: Justin
date: 2026-12-13
branch: browser-test-limit
cost: { minutes: 16, tokens: 33951 }
id: l-22559803
scope: repo
status: active
replaces: l-9499e92b
src: agent
touches:
  - tests/test_browser.py
  - native/relay-server/src/harden/limits.rs
---

## Decided
The browser test raises the per-minute limits on its own servers, to five to ten times the defaults. A new section no longer needs a server of its own just to stay under the limit. The limits themselves are tested by the hardening test.

## Tried and ruled out
Giving each new section its own server: the shared server still ran over on a fast machine, so a different check failed from run to run (a console error for a 429, or sign out). Turning the limits off entirely: a page that polls without end should still show.

## Watch out
A page that asks moderately too often will no longer be caught by this test.

In the code: tests/test_browser.py (ROOMY).
