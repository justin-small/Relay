---
title: "The stress rerun confirmed the lock, page and network map fixes, showed the lost NDI sound came from our own debugger, and found speaker detection ignores its…"
author: Justin
date: 2026-12-26
branch: fix/issues-1204-1218
cost: { minutes: 110, tokens: 556462 }
id: l-07a785f6
scope: repo
status: active
src: agent
touches:
  - README.md
  - app/modules/intercom/static/intercom.js
  - app/modules/intercom/templates/phones.html
  - app/modules/mcp/static/mcp.css
  - app/modules/mcp/static/mcp.js
  - app/modules/mcp/templates/mcp.html
  - app/modules/propresenter/static/slideview.css
  - app/modules/propresenter/static/slideview.js
  - app/modules/signage/static/signage.js
  - app/modules/signage/templates/admin.html
---

## Decided
Rerun of 2026-12-26 on the Windows PC in WSL, old build against merged main, same rig and day.
- Fixed: 0 of 40 phones refused (old 8), no "database is locked" in any run; 100 people opening the pre-service list wait 0.16 s (old 9.3 s); alert pages hold 512 and refuse the rest; the network map's slowest 1% went from 2 s to 43 ms.
- Lost NDI sound (issue 1217) was the test itself: the memory script attached a debugger, which stopped Relay about 5 s each time, longer than the 2 s limit. Three pauses gave three losses, one each; a quiet 20 s gave none, and 12 minutes of full load gave none between the pauses at its start and end.
- Speaker detection (issue 1216) is told one thread but keeps 8 busy, about two cores per process. The speech engines do obey their share, which saved about one core of 9.7.

## Tried and ruled out
- Blaming the merge for missing cameras: both builds listed only 4 of 7 test cameras on most starts, though avahi listed all 7. Cause unknown.
- Reading the slower signed-in check as a plain regression: with 10 or 50 page requests always in flight it went from 7 to 25 ms and 30 to 141 ms, while pages served about doubled. In the 12-minute mixed run it was unchanged at about 4 ms. Waiting for one of the four database connections is the likely cause, not measured.

## Watch out
- Restart the rig until all 7 cameras are listed, or speech never starts and the audio load is lighter than it looks.
- WSL shuts down when the last SSH session ends, which stops the rig: start and measure in one session.
- A command line containing the rig's start command is matched and killed by the rig's own stop step.
- The Videohub 400 replies are the load script choosing ports that do not exist.

In the code: native/relay-diar/src/ffi.rs (parakeet_capi_set_concurrency), native/relay-captions/src/offline/load.rs, native/modules/ndi/src/bus.rs (LOST_AFTER), native/relay-auth/src/db.rs (pool of 4). On the PC: /root/prof-main (full2.sh, cmp.sh, disc.sh, last.sh, procs.py), code in /root/relay-prof-main; the old build is /root/prof.
