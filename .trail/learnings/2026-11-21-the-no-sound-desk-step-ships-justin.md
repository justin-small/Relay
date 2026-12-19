---
title: "The No sound? desk step ships without a live Dante fault try; the real-gear try stays open on #263"
author: Justin
date: 2026-11-21
branch: claude/nosound-desk-263
cost: { minutes: 7, tokens: 94081 }
id: l-e16615a5
scope: repo
status: active
src: agent
touches:
  - app/modules/audio_mixers/__init__.py
  - app/modules/audio_mixers/walk.py
  - app/modules/dante/__init__.py
  - app/nosound.py
  - docs/modules.md
  - tests/test_nosound.py
---

## Decided
Justin (2026-11-21, issue 263): ship the sound desk mute step now and skip injecting faults on the live Dante gear; #263 stays open for that try.

## Tried and ruled out
Read-only reads plus clear/restore of rx2 on the DVS: offered, declined. Read-only only: offered, declined.

## Watch out
The Mac cannot reach the Dante subnet (192.168.253.x); a live try must run ARC through administrator@100.112.56.33 (PowerShell only, no python there) and feed replies to the walk.
In the code: app/modules/audio_mixers/walk.py, app/nosound.py (upstream order), tests/test_nosound.py.
