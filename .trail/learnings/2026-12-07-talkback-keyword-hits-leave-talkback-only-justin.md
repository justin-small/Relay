---
title: "Talkback keyword hits leave Talkback only for alerts marked shared, and an alert's action reuses core's alert buttons, saved messages and slide-tag actions"
author: Justin
date: 2026-12-07
branch: talkback-hit-events-840
cost: { minutes: 28, tokens: 379594 }
id: l-5d1371d7
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/caps.rs
  - native/relay-server/src/modcaps.rs
  - native/modules/talkback/src/outward.rs
  - native/modules/talkback/src/alerts.rs
  - native/modules/talkback/src/lib.rs
  - native/modules/talkback/src/service.rs
  - native/modules/talkback/src/routes.rs
  - native/modules/alert_events/src/events.rs
  - native/modules/alert_events/src/service.rs
  - app/modules/alert_events/templates/admin.html
---

## Decided
Issue 840. Talkback is private, so a hit is told to other parts of Relay only when its alert is marked shared (off by default), and each consumer has its own switch too. An action needs no new registry: it presses a core alert button, shows a saved stage message, or runs one of the slide-tag actions that core and modules already offer. Hits that leave are capped at 10 per 10 s and an action runs at most once in 10 s per alert. The loop guard is a call that whoever speaks Relay's own words makes first (for issue 809).

## Tried and ruled out
Raising alerts through the slide-tag alert action: it signs the alert as ProPresenter, so alerts go through the alert buttons capability. Naming the modules in a server test: the module rules forbid it, so the end-to-end test takes them from the server's module list.

## Watch out
Only Alert events listens so far; boards, the scheduler and rundown have no picker of their own. Nothing calls the loop guard until 809 is built. A server test cannot reach a module's own methods, only its routes.

In the code: native/modules/talkback/src/outward.rs, native/relay-core/src/caps.rs (TALKBACK_HIT, TalkbackHits), native/relay-server/tests/keyword_alerts.rs, native/relay-server/src/lib.rs (modules is pub for that test).
