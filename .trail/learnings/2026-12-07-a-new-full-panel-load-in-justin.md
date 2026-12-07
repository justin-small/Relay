---
title: "A new full panel load in the shared browser test trips the request limit, so give a new panel section its own server"
author: Justin
date: 2026-12-07
branch: talkback-lane-picks-lost
cost: { minutes: 1, tokens: 2193 }
id: l-9499e92b
scope: repo
status: active
src: agent
touches:
  - tests/test_browser.py
---

## Decided
A new browser-test section that signs in to the operator panel gets its own Live server, because one panel load is about 90 requests against a limit of 1200 a minute (issue 832).

## Tried and ruled out
Moving the section later on the shared server, which fails with the same symptom further down (first the account menu check, then Sign out).

## Watch out
It looks like a shell bug because the failing check is far from the new section; the real cause is the limit.

In the code: tests/test_browser.py.
