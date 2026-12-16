---
title: The phone app sizes its layout by window width in three tiers so the iPhone Duo and iPad share one path
author: Justin
date: 2026-12-16
branch: crew-app-live
cost: { minutes: 4, tokens: 39388 }
id: l-aa75082b
scope: repo
status: active
src: agent
touches:
  - apps/mobile/src/components.tsx
  - apps/mobile/src/app/(tabs)/_layout.tsx
  - apps/mobile/app.json
  - apps/mobile/src/screens/ChatScreen.tsx
---

## Decided
Justin, 2026-12-16, asked to adapt the crew app for iPhone Duo and iPad, using Alexander Loth's SwiftUI write-up as a guide. The layout follows the window's own width, never the device: compact under 580pt (phones, Duo outer screen), medium 580 to 819pt (Duo unfolded in portrait, iPad Split View), expanded 820pt and up (Duo unfolded in landscape, full iPad). Medium and wider get two columns; expanded also moves the tab bar to the left. The app is no longer locked to portrait, since a portrait lock keeps the Duo's inner screen from ever reaching landscape.
In the code: `useCanvas`, `canvasFor` and `useWide` in `apps/mobile/src/components.tsx`; `tabBarPosition` in `apps/mobile/src/app/(tabs)/_layout.tsx`; `orientation` in `apps/mobile/app.json`.

## Tried and ruled out
The old single 700pt cut-off for "wide": the Duo unfolded in portrait is about 669pt, so it stayed on the phone layout.
The app-resizability skill from Xcode: it was not loaded in the session, so the article was the only guide.

## Watch out
The simulator's original "iPhone Duo" can lose its data folder and then cannot boot. Delete it with `xcrun simctl delete <udid>` and create a new one on the runtime named `com.apple.CoreSimulator.SimRuntime.iOS-27-2-iPhone19-4`; the plain iOS-27-2 runtime refuses the Duo device type.
Changing orientation in `app.json` needs `npx expo prebuild -p ios --no-install`, then `LANG=en_US.UTF-8 pod install` in `apps/mobile/ios`.
