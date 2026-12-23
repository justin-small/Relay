---
title: "Phone push notifications wait until push is set up, and the watch apps come after the phone parts"
author: Justin
date: 2026-12-23
branch: fix/mobile-audit
cost: { minutes: 47, tokens: 564839 }
id: l-30aa7698
scope: repo
status: active
src: agent
touches:
  - apps/mobile/src/data/keychain.ts
  - apps/mobile/src/screens/Cover.tsx
  - apps/mobile/src/data/relay.ts
  - apps/mobile/src/data/prefs.ts
  - apps/mobile/src/data/alerts.ts
  - apps/mobile/src/state/crewStore.ts
  - apps/mobile/src/screens/ProfileSheet.tsx
  - apps/mobile/src/screens/NoticeScreen.tsx
  - apps/mobile/src/screens/LockScreen.tsx
  - apps/mobile/src/app/_layout.tsx
---

## Decided
- Phone push notifications are skipped for now: push is not set up yet (Justin, Dec 23).
- For the iOS and Android crew apps, the phone features come first; the Apple Watch and Wear OS apps stay open.
- A phone in landscape counts as wide, so it shows the side rail. The rail takes that side's safe-area inset and the page must not take it again, or the labels are squeezed and the page is padded twice.
- Beside a cutout the rail and the chat channel list are narrower; iPad is unchanged.
- The rotation test reads the window's size.

## Tried and ruled out
- Building push now, and building the watch apps in the same pass: Justin chose neither.
- Reading the app element's frame in the UI test: on iOS 27.2 it stays portrait after rotating although the app does rotate.

## Watch out
- The background check-in and local reminders are what the phone app has until push exists.

In the code: GitHub issues 1138, 1139, 1140.
- On a brand-new simulator the UI test sometimes keeps only the first of two typed characters. Waiting for the keyboard did not fix it.
- The Android intercom module needs React Native as a Gradle dependency of its own; TypeScript checks do not compile it.

In the code: apps/mobile/src/components.tsx (Rail, Screen), apps/mobile/src/app/(tabs)/_layout.tsx, apps/mobile/scripts/ios/StoreTests.swift.
