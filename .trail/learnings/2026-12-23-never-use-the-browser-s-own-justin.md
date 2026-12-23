---
title: "Never use the browser's own confirm, alert or prompt in the panel, because the desktop app answers or drops them without showing anything"
author: Justin
date: 2026-12-23
branch: main
cost: { minutes: 28, tokens: 175599 }
id: l-24678db4
scope: repo
status: active
src: agent
touches:
  - app/static/admin.js
  - app/static/relay-ui.js
  - app/static/components.css
  - tests/js/relay_ui.test.mjs
  - tests/js/stream.test.mjs
  - app/modules/intercom/static/live.js
  - native/modules/signalmap/src/lib.rs
---

## Decided
The shared yes-or-no and text questions are in-page dialogs.

## Tried and ruled out
Keeping window.confirm: the Tauri dialog plugin injects a script into every page that replaces confirm with an async call. The panel is remote content with no IPC permission, so the call fails, and `!!` of the returned promise is always true: every destructive action went ahead unasked. alert goes the same way and shows nothing.

## Watch out
Read from the plugin's source, not watched on a running desktop app. Browser tests cannot see it.

In the code: relayUI.confirm and relayUI.ask; tauri-plugin-dialog src/init-iife.js.
