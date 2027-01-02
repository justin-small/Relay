---
title: "Browser tests run on e2e; pictures, API tests and the iOS App Store run stay where they are"
author: Justin
date: 2027-01-02
branch: test/e2e-browser-tests
cost: { minutes: 38, tokens: 697359 }
id: l-633f37b6
scope: repo
status: active
src: agent
touches:
  - tests/e2e/e2e.config.ts
  - tests/e2e/support/test.ts
  - tests/e2e/support/style-probe.ts
  - tests/e2e/viewer.e2e.ts
  - tests/e2e/roles.e2e.ts
  - tests/e2e/support/page-log.ts
  - tests/e2e/shell.e2e.ts
  - tests/e2e/styles.e2e.ts
  - tests/e2e/talkback.e2e.ts
  - tests/e2e/support/pages.ts
---

## Decided
The user asked to move every applicable test to e2e.com's runner (2027-01-01). Everything a person does in a browser moved: the page, role, shell, style, talkback, signage, stage and module checks, the content security policy check, and the nine operator jobs on the made-up church. The Python versions are deleted, so there is one copy.

In the code: tests/e2e, run with `npx e2e run`; CI job "Tests (browser)" kept its name because branch protection may ask for it.

## Tried and ruled out
- Letting e2e start its own browser: it has no switch for the panel's self-signed certificate. The tests start Chromium themselves with that check off and e2e attaches over DevTools (support/chromium.ts).
- Relying on e2e for page faults: it records script errors, console errors and failed requests in its trace but does not give them to a test. support/page-log.ts listens to the same browser for them.
- Moving the picture comparison (tests/visual.py): e2e has no phone emulation, whole-page pictures or a comparison like ours.
- Moving tests that only talk HTTP, the node unit tests and the Rust tests: they open no browser. The iOS StoreTests are an App Store run on an installed Release build and were left.

## Watch out
- e2e's text reads give only what is drawn. Use `held()` for hidden text.
- Locators are strict: two matches are an error, where Playwright for Python's page.click took the first.
- Waiting for "no request running" never ends on pages with long polls or slow network looks; `log.quiet()` leaves those out.
- Two tabs of one test share storage. On the alert page a second phone must be open before the first is named, or both have the name.
- e2e sends usage data unless told not to; the config turns it off for runs, but other e2e commands need E2E_TELEMETRY_DISABLED=1.
