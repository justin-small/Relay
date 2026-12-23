---
title: "An alert ends on the panels and screens it was sent to, even if the settings changed while it was on"
author: Justin
date: 2026-12-23
branch: fix/1070-1079-audit
cost: { minutes: 24, tokens: 579369 }
id: l-ed30b58d
scope: repo
status: active
src: agent
touches:
  - native/relay-show/src/alerts/mod.rs
  - native/relay-show/src/screens.rs
  - native/relay-server/src/screens_routes.rs
  - native/relay-server/src/show.rs
  - app/static/admin.js
  - app/static/alert-screen.js
  - tests/js/alert_screen.test.mjs
  - tests/js/intercom_page.mjs
  - native/relay-show/tests/alerts.rs
  - firmware/relay-display/main/alert_format.h
---

## Decided
An alert keeps the list of panels and screens it reached when it was pressed. Ending, acknowledging and catching up a reconnecting screen use that list, and saving new settings moves it: removed targets are told it ended, added ones that it is on. Working the targets out again from the settings at end time left screens flashing that had been taken off the button.
In the code: native/relay-show/src/alerts/mod.rs (retarget, subscribe_screen).

## Tried and ruled out
Removing a deleted place from buttons through the normal save: validation refuses a button left with nowhere to flash, so the settings are written directly and the next save asks for a target.

## Watch out
A panel still cannot acknowledge per screen: the first tap stops the alert everywhere, as before. The browser alert screen now shows the next alert that is still on after one ends.
