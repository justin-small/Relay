---
title: "The phone app must keep a demo with sample data, so people and app store reviewers can try it without a Relay"
author: Justin
date: 2026-12-16
branch: crew-app-live
cost: { minutes: 25, tokens: 525557 }
id: l-fe5b2565
scope: repo
status: active
src: agent
touches:
  - apps/mobile/src/data/demo.ts
  - apps/mobile/src/data/relay.ts
  - apps/mobile/src/state/crewStore.ts
  - apps/mobile/src/data/alerts.ts
  - apps/mobile/src/screens/ConnectScreen.tsx
  - apps/mobile/src/screens/HomeScreen.tsx
  - apps/mobile/src/screens/ProfileSheet.tsx
  - apps/mobile/README.md
  - apps/mobile/src/components.tsx
  - apps/mobile/src/screens/styles.ts
---

## Decided
Justin asked (2026-12-16) for the sample data mode to come back after connecting the app to a real Relay removed it: people need to see how it operates and Apple has to be able to test it with no server.
In the code: apps/mobile/src/data/demo.ts answers the same paths as Relay, so screens do not know the difference.
Justin, 2026-12-16: the iOS app must meet Apple's Human Interface Guidelines, but without the Liquid Glass look. So the tab bar, headers and back button are drawn by the app.
Justin, 2026-12-16: keep the Talk button in the bottom bar of `apps/mobile/src/app/(tabs)/_layout.tsx`. This corrects the earlier note above that it was hidden.
The app shows privacy, terms and contact links both before sign-in and in Profile, because App Review requires them. The public privacy policy has its own phone app section. The Talk tab stays; its text points to the intercom on the web page instead of saying it is not built.

## Tried and ruled out
Separate sample state inside the store or screens: it drifts from the real screens. Answering at the request layer keeps one code path.
Native tab and navigation bars: built with Xcode 27 they come out as glass, and the old compatibility switch in the Info.plist is ignored there. The Talk tab is hidden, not deleted, until the intercom works, because a placeholder screen fails App Review.
Overriding the temporary precise-location purpose string from the Expo app config: the location plugin keeps its own default. The app never asks for temporary precise location, so it was left.

## Watch out
A new server path the app starts calling needs an answer in the demo too, or that screen shows an error in the demo. Sample state lives in memory and starts over when the app is reopened.
System-drawn pieces (switches, alerts, share sheet, keyboard) still take the system's look.
In the code: apps/mobile/src/app/(tabs)/_layout.tsx, apps/mobile/src/components.tsx
`TalkScreen` still only says the intercom is not in the app yet, which app store review may reject.
Chat has delete but no report or block, which App Review may reject. A prebuild without install removes the iOS pods, so run pod install before building.

In the code:
`apps/mobile/src/screens/LegalLinks.tsx`, `site/public/privacy.html`, submission notes in `apps/mobile/APP_REVIEW.md`. After `npx expo prebuild -p ios --no-install`: `LANG=en_US.UTF-8 pod install` in `apps/mobile/ios`.
