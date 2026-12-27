---
title: "NDI discovery misses Windows senders that answer by multicast, and one PTZ camera's ONVIF preset list is refused for a wrong length"
author: Justin
date: 2026-12-27
branch: fix/rf-monitor-leftovers
cost: { minutes: 18, tokens: 211790 }
id: l-30fed1c2
scope: repo
status: active
src: agent
touches:
  - native/modules/ndi/src/discovery.rs
  - native/modules/cameras/src/onvif.rs
  - tests/_live.py
  - native/modules/cameras/src/routes.rs
  - native/modules/blackmagic/src/routes.rs
  - native/modules/ndi/src/routes.rs
  - native/modules/ndi/src/service.rs
  - native/modules/cameras/src/ptz.rs
---

## Decided
2026-12-27, live test for issue 1245 on real gear, watching only (no switcher or camera was controlled). Nothing was fixed yet.

A Windows PC's NDI source never appeared in Relay. The PC answers the discovery question by multicast to port 5353 only, never back to the port that asked. Relay asks from a random port and listens only there, so it does not hear the answer. A camera and a Mac also answer the asking port, so they appear.

A baptistry PTZ camera (NDI HX2, gSOAP 2.8 web service) sends its ONVIF preset list with a Content-Length 83 bytes longer than the body and then closes. Relay drops the whole reply and says the camera did not answer. curl reports the same short transfer.

## Tried and ruled out
Asking for a unicast answer (the QU bit): the PC still answers only by multicast. Sending the question straight to the PC: no answer.
Slow camera as the cause of the preset failure: it answers in under 0.1 s.

## Watch out
The same camera has ONVIF on and says it is discoverable, but never answers WS-Discovery, not even asked directly. Add it by address.
Its RTSP description labels /live/av0 as 640x360 but the stream is 1920x1080; the video itself is right.
NDI health read "bad" on this camera over Wi-Fi with no dropped frames; not yet tried on a wire.

In the code: native/modules/ndi/src/discovery.rs scan(); native/modules/cameras/src/onvif.rs call().
