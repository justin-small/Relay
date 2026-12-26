---
title: "Visual tests run a made-up church on the fake gear, and keep one set of pictures per operating system"
author: Justin
date: 2026-12-26
branch: main
cost: { minutes: 85, tokens: 1011913 }
id: l-992d7c79
scope: repo
status: active
src: agent
touches:
  - ".github/workflows/signage-apps.yml"
  - AGENTS.md
  - README.md
  - app/modules/signage/migrations/0006_devices.sql
  - app/modules/signage/static/player.js
  - app/modules/signage/static/signage.js
  - app/modules/signage/templates/admin.html
  - apps/signage-android/.gitignore
  - apps/signage-android/README.md
  - apps/signage-android/app/build.gradle.kts
---

## Decided
Every page is looked at on a real Relay set up against the fake gear, with settings the mock device test already proves, rather than on canned page data. Pictures are kept per operating system because each draws text its own way. Moving parts are frozen or rewritten to fixed text in the page; only parts that cannot repeat are hidden. The page is told of a made-up computer (one address, one port, one sound card), because the pictures are committed and must not show a real one.

## Tried and ruled out
Rewriting only the host name: the audio page, the security page and the network map still drew this Mac's sound cards, a second host name and its addresses, and the lists were as long as the computer had ports. Replacing them in every answer the page reads fixed both.
Taking the plan's times from the present moment at each request: the rundown moved by a pixel between runs. They now count from the minute the mock started, and the church's time zone puts that minute in its afternoon, so no service crosses midnight.
Keeping a picture after two that agree, alone: a sound desk that dropped out for a few seconds on a busy computer was kept as right. The run now waits until every fake is connected before each picture it keeps.

## Watch out
Recording keeps faults too: look at the report first. The list of alerts orders two of the same second at random. A second tap on an alert within 0.8 s is ignored, and a schedule that starts the captions counts as in use and cannot be deleted. Building the mock and the server in one cargo command makes the tests rebuild the server.

In the code: tests/visual.py, tests/_shots.py (STILL, told_of), tests/_church.py (settle, ZONE), native/relay-server/examples/relay-mock/church.rs, docs/visual-testing.md.
