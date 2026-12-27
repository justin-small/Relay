---
title: "NDI search listens on the shared mDNS port too, and an ONVIF preset list that stops early is kept"
author: Justin
date: 2026-12-27
branch: fix/live-camera-checks-1245
cost: { minutes: 14, tokens: 124237 }
id: l-10242797
scope: repo
status: active
replaces: l-30fed1c2
src: agent
touches:
  - native/modules/ndi/src/discovery.rs
  - native/modules/cameras/src/onvif.rs
  - native/modules/cameras/tests/audit.rs
  - native/modules/ndi/tests/ndi.rs
  - native/relay-core/src/http.rs
  - native/relay-core/src/net.rs
  - native/relay-server/tests/netsock.rs
  - native/relay-server/src/net/netsock.rs
  - native/modules/cameras/src/ptz.rs
  - native/modules/blackmagic/src/atem.rs
---

## Decided
2026-12-27, live test and fixes for issue 1245 on real gear.

The NDI search now also listens on the group's own port. A Windows PC's NDI source answers the discovery question by multicast to port 5353 only, never back to the port that asked, so Relay never saw it. With the fix the PC is found.

An ONVIF preset list that stops early is read up to its last whole tag. A baptistry PTZ camera (gSOAP 2.8) always closes the connection 83 bytes early, losing only the closing tags, and Relay threw the whole list away. Only the preset list is lenient; every other ONVIF reply that stops early is still refused.
2026-12-27, watched live for issue 1245 without controlling the switcher. Relay publishes the switcher's own tally, not each mix effect's Program. Through two real transitions the tally moved to the right camera, and both cameras showed on air for the 0.3 s they were mixed.

M/E 2 had a camera on Program the whole time, but no output carried M/E 2. The switcher did not count that camera as on air once M/E 1 left it. That is right, not a missed tally.

## Tried and ruled out
Asking for a unicast answer (the QU bit), or asking the PC directly: it still answers only by multicast, or not at all.
Requiring the closing envelope tag before accepting a short reply: this camera never sends it.

## Watch out
The other mDNS searches (Blackmagic, Dante, ProPresenter, the network map) still ask from a port of their own and do not listen on 5353, so they can miss devices the same way. Not seen on a real device yet.
The same camera never answers WS-Discovery, even asked directly. Add it by address.
It accepts VISCA preset 90 and saves nothing; recalling 90 or 91 goes to pan, tilt and zoom zero. Slot 80 works. Relay offers 1 to 99.
Its preset list names many slots with all positions zero whether or not they are saved, so an import fills Relay's 32 places with slots that may be empty.
NDI health read "bad" on this camera over Wi-Fi with no dropped frames; not yet tried on a wire.

In the code: native/modules/ndi/src/discovery.rs scan_at(); native/modules/cameras/src/onvif.rs call_for().
A camera can be on an M/E's Program with its tally off. Check which M/E the outputs carry before calling it a fault.
Phone and panel tally lights were not checked.

In the code: the viewer port's /stream?stream=tally; parse_tally() in native/modules/blackmagic/src/atem.rs.
