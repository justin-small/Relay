---
title: The phone apps sign in with a normal Relay password session and trust only the certificate fingerprint in the invite
author: Justin
date: 2026-12-16
branch: ban-expect
cost: { minutes: 52, tokens: 679065 }
id: l-3a454c35
scope: repo
status: active
src: agent
touches:
  - native/modules/crew/src/routes.rs
  - native/modules/crew/src/notifications.rs
  - native/modules/crew/tests/routes.rs
  - app/modules/crew/templates/admin.html
  - app/modules/crew/static/crewadmin.js
  - apps/mobile/src/data/relay.ts
  - app/modules/crew/static/crew.js
  - native/modules/crew/src/chat.rs
  - native/relay-server/src/accounts/me.rs
  - apps/mobile/modules/relay-pinned-http/index.ts
---

## Decided
The React Native crew apps (chosen over the separate SwiftUI and Compose apps of the open epics) use no new sign-in API: they post the ordinary login form and keep the session cookie. All traffic goes through a small local native module that trusts exactly one certificate by SHA-256, because the built-in fetch refuses Relay's self-signed certificate. A pairing link opened from outside the app is ignored, so a link cannot choose where a password is sent.
Keep the database classes' constructors through the Android shrinker, set in the app's own settings file because the Android folder is generated.

## Tried and ruled out
Refreshing the first tab on screen focus: after signing in swaps the screens, the first tab never gets a focus event, so Home stayed empty while other tabs worked. Testing from an Android emulator through 10.0.2.2 against a loopback-bound Relay: refused as an unknown host name.
Trusting a successful release build: it built and installed, then died at startup before any app code ran. Typecheck, lint and expo-doctor all passed.

## Watch out
No push to a closed app and no intercom in the app yet. A session lasts 30 days.
In the code: apps/mobile/modules/relay-pinned-http, apps/mobile/src/data/relay.ts, apps/mobile/src/screens/HomeScreen.tsx (timer instead of focus). Use `adb reverse` and 127.0.0.1 from the emulator. ~/.gradle points at an external drive; build with GRADLE_USER_HOME=/tmp/relay-gradle-home when it is unplugged.
Always launch the Android release build after adding a native package.
In the code: apps/mobile/app.json, expo-build-properties android.extraProguardRules "-keep class * extends androidx.room.RoomDatabase { <init>(); }". The crash is NoSuchMethodException WorkDatabase_Impl.<init>, from WorkManager pulled in by expo-background-task.
