---
title: "Loupe is only for hand checks of the phone app; it replaces no tests or emulators, and the old SwiftUI prototype is deleted"
author: Justin
date: 2026-12-23
branch: main
cost: { minutes: 32, tokens: 195441 }
id: l-f653a8f2
scope: repo
status: active
src: agent
touches:
  - AGENTS.md
  - ios/RelayCrew/RelayCrew/Presentation/Screens/ContentView.swift
  - apps/mobile/scripts/ios/run.rb
  - ios/RelayCrew/.claude/hooks/guard-protected-files.sh
  - apps/mobile/scripts/ios/StoreTests.swift
---

## Decided
Justin asked to move all testing to Loupe. Loupe drives devices that already exist and is not a test runner, so only hand checks of the phone app moved to it. Justin then had the old SwiftUI prototype deleted and testing done on the Expo app.
In the code: AGENTS.md "Manual phone and simulator checks use Loupe"; apps/mobile/scripts/ios/run.rb is the automated iOS test.

## Tried and ruled out
Moving Rust, Python, JS, browser or panel firmware tests to Loupe: there is no device screen, or the target is not supported.
Removing emulators because Loupe is installed: it replaces none of them.

## Watch out
One file is left under the old app's folder on purpose, because the repo's edit hook runs it from there.
The iOS test fails at its rotation step on simulators (Relay issue 1116).
In the code: ios/RelayCrew/.claude/hooks/guard-protected-files.sh, wired in .claude/settings.json.
