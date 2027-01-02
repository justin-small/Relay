---
title: The Apple signage Xcode project is kept in the repository and takes the web player script straight from the signage module
author: Justin
date: 2027-01-02
branch: main
cost: { minutes: 40, tokens: 521869 }
id: l-d499aa76
scope: repo
status: active
src: agent
touches:
  - apps/signage-apple/RelaySignage.xcodeproj/project.pbxproj
  - apps/signage-apple/RelaySignage.xcodeproj/xcshareddata/xcschemes/RelaySignage.xcscheme
  - ".github/workflows/signage-apps.yml"
  - apps/signage-apple/README.md
  - apps/signage-apple/Info.plist
  - ".gitleaksignore"
  - desktop/src-tauri/Cargo.lock
  - tests/test_audio_mixers_live.py
  - tests/test_mock_devices_live.py
  - app/modules/ableton/templates/ableton.html
---

## Decided
The Apple signage app has a hand-written Xcode project with synchronized folders, so new Swift files join without project edits. The web player script is a plain resource pointing at the signage module's copy, so no build script or second copy is needed. The user removed an old hook that stopped agents writing project files.
The shared on-air notification file was renamed to the same extension as the iOS one. The iOS Live Activity had never run: the bundler tries each extension in turn with all platform variants, so a shared `.ts` file beat the `.ios.tsx` one. The type checker and lint passed, and the failed call was swallowed.

## Tried and ruled out
- A generator spec (XcodeGen): offered, not chosen; it adds a tool to install locally and in CI.
- Making the project by hand in Xcode: offered, not chosen.
- Widget plugin setup and Info.plist keys: both were fine.

## Watch out
Only simulators were used: unit tests on iPhone, builds and first screen on iPhone and Apple TV. The CI job had not run when this was written.

In the code: apps/signage-apple/RelaySignage.xcodeproj, job "apple" in .github/workflows/signage-apps.yml.
iOS refuses to start a Live Activity while the app is in the background ("Target is not foreground"). A camera that goes live after the phone is locked shows none, even on the intercom. Fixing that needs a design choice (keep one running while off air, or push).
Seen only on a simulator with the demo data.

In the code: apps/mobile/src/data/onAir.tsx and onAir.ios.tsx, follow() in apps/mobile/src/state/tallyStore.ts.
