---
title: "The watch apps are remote controls for the phone, and the Apple Watch target must not share a name with the phone's watch link"
author: Justin
date: 2026-12-24
branch: feat/watch-apps
cost: { minutes: 37, tokens: 216582 }
id: l-657cd0f0
scope: repo
status: active
src: agent
touches:
  - apps/mobile/src/state/talkStore.ts
  - apps/mobile/src/app/_layout.tsx
  - tests/js/phone_app.test.mjs
  - apps/mobile/src/state/watchLink.ts
  - apps/mobile/app.json
  - apps/mobile/README.md
  - apps/mobile/watch/ios/App/RelayWatchApp.swift
  - apps/mobile/watch/ios/Shared/CrewState.swift
  - apps/mobile/watch/ios/Widget/TallyWidget.swift
  - apps/mobile/watch/wear/src/main/java/com/relay/crew/wear/CrewState.kt
---

## Decided
- The watches hold no sign-in or microphone: the phone sends state and does what the watch asks, over WatchConnectivity and the Wearable Data Layer.
- With no camera chosen the watch shows no tally at all, not a "No camera" box, and it buzzes as the camera goes live (Justin).
- A Talk press the watch stops repeating is released outright, never treated as a tap, which would latch the mic open.

## Tried and ruled out
- Naming the Apple Watch app target the same as the phone's native watch module: the pod's scheme shadowed the app's, so building the watch scheme silently built the library and left the old app.

## Watch out
- A freshly paired simulator reports the watch app as not installed until both apps are installed again.
- Simulator deliveries from phone to watch can lag by many seconds; wait before calling it broken.

In the code: apps/mobile/watch, apps/mobile/plugins/with-watch.js, apps/mobile/src/state/watchLink.ts.
