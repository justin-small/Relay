---
title: Pixel Fold needs a stable chat input but a fresh Home layout
author: Justin
date: 2026-12-22
branch: main
cost: { minutes: 29, tokens: 319254 }
id: l-dd9f96d0
scope: repo
status: active
src: agent
touches:
  - apps/mobile/src/components.tsx
  - apps/mobile/src/app/(tabs)/_layout.tsx
---

Keeping every Screen mounted on Android preserved chat input across folds but Home kept a stale width and hid its Full plan column behind the rail on Pixel Fold and Pixel 9 Pro Fold. Keep the width key for scroll pages. The Pixel Fold also lost focus when rotating from the left rail to bottom tabs even with a stable Chat input. Using a right rail kept focus through rotation. Use the demo notification before opening Chat and set fold_lock_behavior_setting for cover continuity during the emulator run.
