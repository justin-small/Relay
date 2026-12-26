---
title: "Under full load Relay refuses phones because of deferred database transactions, slows on audio routes, and its memory growth on Linux is not a leak"
author: Justin
date: 2026-12-26
branch: main
cost: { minutes: 93, tokens: 575874 }
id: l-645b7e42
scope: repo
status: active
src: agent
touches:
  - native/relay-audio/src/routing.rs
  - native/relay-audio/src/channels.rs
  - native/relay-show/src/gear.rs
  - native/relay-auth/src/db.rs
  - native/modules/ndi/src/render.rs
  - native/relay-show/src/alerts/mod.rs
  - tools/stress.py
  - tests/test_mock_devices_live.py
  - tests/test_mcp.py
---

## Decided
Stress run of 2026-12-25 with every module on, on the Windows PC in WSL. Nothing was fixed in the repo; these are the causes to start from.
- Phones refused or dropped with "database is locked": transactions that read first and then write fail within microseconds, without using the 5 s busy wait. A trial build that took the write lock at the start of every transaction had no failures in two runs; the current build refused 6 to 8 of 40 phones in each of two runs.
- The crew page's pre-service list and four Network and routing requests each ask the database once per audio route, so 50 people opening the crew page together wait over 4 s with about 770 routes.
- Memory climbs to 0.7 to 1.5 GB but the program holds about 38 MB of it: the rest is freed memory the Linux allocator keeps.

## Tried and ruled out
- A leak: the allocator's own count of bytes in use stayed flat through eight loads while resident memory rose by 176 MB.
- Limiting the allocator to two arenas: it lowered memory by about a quarter but page throughput fell from 187 to 130 a second (one run each).
- Closing an NDI preview as the cause of "Audio input lost": eight open and close cycles on two sources lost nothing. The cause is unknown.

## Watch out
- The NDI admin request looks slow in WSL (about 240 ms) partly because it looks for a browser in every PATH folder, and 32 of 46 were on the Windows drive. Do not take that number as native speed.
- The alert overlay's stream keeps only 64 listeners and closes the oldest.

In the code: native/relay-audio/src/routing.rs (listing, wanted_rows), native/relay-audio/src/channels.rs (root_id, sync), native/relay-show/src/gear.rs (ports_sync), native/relay-auth/src/db.rs (pool of 4), native/modules/ndi/src/render.rs (candidates), native/relay-show/src/alerts/mod.rs (MAX_SENDER_STREAMS). The rig is in /root/prof on the PC: up.sh, ab.sh, soak.sh.
