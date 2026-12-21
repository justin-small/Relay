---
title: "The phone app's chat box must add the top safe area when it moves above the keyboard"
author: Justin
date: 2026-12-21
branch: fix/security-alerts
cost: { minutes: 22, tokens: 508496 }
id: l-f2dd1b38
scope: repo
status: active
src: agent
touches:
  - tests/test_browser.py
  - ".github/workflows/tests.yml"
  - desktop/src-tauri/src/backend.rs
  - desktop/src-tauri/src/main.rs
  - desktop/src-tauri/src/proxy.rs
  - tests/run_all.py
  - ".gitleaksignore"
  - apps/mobile/package-lock.json
  - apps/mobile/package.json
  - docs/mockups/access-review/demo.js
---

## Decided
The chat screen passes the top safe-area inset as the keyboard offset on both platforms. 2026-12-20: on an 11-inch iPad in landscape the keyboard covered the message box; with the inset it sits above, on the iPad and on an iPhone 18 Pro.

In the code: `keyboardVerticalOffset={insets.top}` in apps/mobile/src/screens/ChatScreen.tsx.

## Tried and ruled out
An offset only on Android (what the code had). The keyboard view sits inside Screen's centred column, so it measures its position from the column and never sees the inset above it.

## Watch out
Any other screen that puts a keyboard-avoiding view inside Screen needs the same offset. Android was not rechecked after this change.
