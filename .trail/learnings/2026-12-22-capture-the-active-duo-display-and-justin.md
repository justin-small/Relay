---
title: Capture the active Duo display and preserve simulator Keychain access
author: Justin
date: 2026-12-22
branch: codex/ios-app-store
id: l-c38dff45
scope: repo
status: active
src: agent
touches:
  - apps/mobile/APP_REVIEW.md
---

StoreTests needs default Xcode simulator signing because SecureStore fails with Keychain error -34018 in unsigned builds. On open Duo, XCUIScreen.main returned the inactive black cover. XCUIScreen.screens includes both displays, but XCTest rounded the inner capture down to 2006 by 2852. Use simctl io screenshot on the active inner display for native pixel dimensions.
