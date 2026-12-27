---
title: "A signage kiosk opens itself again when its lock ends, and a refused web page is found through the WebView's console"
author: Justin
date: 2026-12-27
branch: fix/tablet-findings
cost: { minutes: 30, tokens: 322361 }
id: l-714101d5
scope: repo
status: active
src: agent
touches:
  - apps/signage-android/app/src/main/AndroidManifest.xml
  - apps/signage-android/app/src/main/java/com/relay/signage/Kiosk.kt
  - apps/signage-android/app/src/main/java/com/relay/signage/Settings.kt
  - apps/signage-android/app/src/main/java/com/relay/signage/MainActivity.kt
  - apps/signage-android/app/src/main/res/values/strings.xml
  - apps/signage-android/app/src/main/java/com/relay/signage/Feeds.kt
  - apps/signage-android/app/src/test/java/com/relay/signage/LiveTest.kt
  - apps/signage-apple/RelaySignage/Feeds.swift
  - apps/signage-apple/RelaySignage/Model.swift
  - apps/signage-apple/RelaySignage/Live.swift
---

## Decided
The signage app comes back after its process ends because Android tells the device's owner that the lock ended; the app then opens itself unless somebody chose to close it. A web page that refuses to be framed is skipped and named on the Signage page: Relay's own check says so for public sites, and the Android app reports it for the rest.

## Tried and ruled out
- Making the app the device's Home screen while it is locked: checked on a tablet, Android goes back to the launcher already open behind the app and never opens the preferred Home screen.
- Hearing of a refused frame through the WebView's error callback: it is never called for X-Frame-Options or frame-ancestors (WebView 140). Only a console message tells, and it gives the site's origin, not the frame's address, so the player decides by whether the item's frame has frames inside it.

## Watch out
The console wording is Chromium's own and may change. Other browsers and the Apple app only skip pages that Relay's check found refusing.

In the code: KioskAdmin.onLockTaskModeExiting, Player.kt onConsoleMessage, SignagePlayer.frameFailed in player.js.
