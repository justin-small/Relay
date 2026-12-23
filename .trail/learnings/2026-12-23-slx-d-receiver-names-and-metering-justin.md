---
title: "SLX-D receiver names and metering were taken from the Companion module, not from Shure's own document"
author: Justin
date: 2026-12-23
branch: fix/dev-audit
cost: { minutes: 35, tokens: 900563 }
id: l-11858a09
scope: repo
status: active
src: agent
touches:
  - native/modules/dante/src/lib.rs
  - native/modules/dante/src/monitor.rs
  - native/modules/dante/src/service.rs
  - native/modules/dante/src/metering.rs
  - native/modules/dante/src/routing.rs
  - native/modules/dante/src/routes.rs
  - app/modules/dante/static/dante.js
  - native/modules/dante/tests/monitor.rs
  - app/modules/dante/templates/dante.html
  - native/modules/dante/tests/dante.rs
---

## Decided
While closing the audit findings for wireless mics, SLX-D support was written from the open-source Bitfocus Companion module for Shure receivers, because Shure's command-strings page could not be fetched.
In the code: native/modules/wireless_mics/src/shure.rs. SLX-D uses TX_MODEL, TX_BATT_BARS, TX_BATT_MINS and a SAMPLE line of peak, audio and RF numbers, each offset by 120.

## Tried and ruled out
Fetching Shure's SLX-D command strings page: it redirected and then refused automated requests.

## Watch out
None of this has been checked on a real SLX-D receiver. The fake receiver in the tests only repeats the same belief, so passing tests do not prove it.
