---
title: "The 10-inch panel joins the strongest access point of its network, not the first one it hears"
author: Justin
date: 2026-12-20
branch: claude/panel-wifi-strongest-ap
cost: { minutes: 24, tokens: 48344 }
id: l-2fbc406b
scope: repo
status: active
src: agent
touches:
  - firmware/relay-display/README.md
  - firmware/relay-display/components/relay_button/include/button_policy.h
  - firmware/relay-display/main/boards/jc8012p4a1c.h
  - firmware/relay-display/main/button.cpp
  - firmware/relay-display/main/button.h
  - firmware/relay-display/main/caption_view.cpp
  - firmware/relay-display/main/device_pages.cpp
  - firmware/relay-display/main/device_pages.h
  - firmware/relay-display/main/feeds.cpp
  - firmware/relay-display/main/intercom_client.cpp
---

## Decided
In a building with several access points the panel read a weak signal because the default scan joins the first one heard. The 10-inch panel now scans every channel and picks the strongest. The CrowPanel is frozen and keeps the default.
In the code: `firmware/relay-display/main/net.cpp`, `set_station`. The diagnostics in `firmware/relay-display/main/diag.cpp` log which access point it joined.
## Watch out
It chooses when joining only; it does not move to a stronger one while connected. The `Hosted RPC_Resp [0x237]` warning in logs was the diagnostics asking for setup network clients while that network was off.
