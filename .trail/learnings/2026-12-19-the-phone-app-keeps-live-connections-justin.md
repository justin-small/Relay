---
title: The phone app keeps live connections and intercom audio signalling on the same pinned certificate as its other calls
author: Justin
date: 2026-12-19
branch: crew-app-talk
cost: { minutes: 113, tokens: 1404713 }
id: l-e60ab45b
scope: repo
status: active
src: agent
touches:
  - app/modules/crew/migrations/0015_app_phones.sql
  - native/modules/crew/src/store.rs
  - native/modules/crew/src/devices.rs
  - native/modules/crew/src/lib.rs
  - native/modules/crew/src/routes.rs
  - native/relay-core/src/caps.rs
  - native/relay-server/src/modulehost.rs
  - native/relay-server/src/app.rs
  - apps/mobile/modules/relay-pinned-http/ios/PinnedLink.swift
  - apps/mobile/modules/relay-pinned-http/ios/RelayPinnedHttpModule.swift
---

## Decided
The app's native pinned module also opens WebSockets and event streams, and a script-level WebSocket stands in for the
platform one for the paired Relay only, so LiveKit (which makes its own sockets) connects over the self-signed certificate.
Each install sends its own user agent, which is what makes it listable and revocable among the account's phones.
The invite also carries Relay's .local name, used when the address stops answering.
In the code: apps/mobile/src/data/link.ts, apps/mobile/src/data/agent.ts. LiveKit is given wss://host/intercom with
single-connection mode off.
Phones away from the building use the existing remote access tunnel, under one prefix that only opens the routes a module lists for that account (the crew module's setting: off, operators and admins, or everyone). The panel stays hidden from the tunnel. A setting, not a permission, because permissions here are only role-based. The outside address is checked against public certificate authorities; the pinned certificate stays the only one trusted on the church network. Outside talk reuses the remote crew phone sign-in, which now also accepts the app's signed-in session.

In the code: native/relay-server/src/outside.rs, Module::outside_routes, apps/mobile/src/data/{relay,remoteTalk}.ts.
Tried through a real tunnel on 2026-12-18 with an Android tablet: chat, the event stream and talk worked away, and chat worked back on the local link. A throwaway Relay was enrolled with a one-day code, then released.
Each new receiving connection to Cloudflare gets its own factory. Reusing one, the second connection was Connected and received packets but never handed out an audio frame, so a remote phone that reconnected (a channel change, a network switch) was not heard by anyone.

In the code: `pull` in native/modules/intercom_remote/src/media.rs.

## Tried and ruled out
Single-connection mode: the client then asks for /rtc/v1, which Relay's proxy does not serve.
Stripping the prefix in a Router::layer: axum layers run after the route is chosen, so every prefixed request was a 404 that the sign-in check turned into "wrong password". The rewrite wraps the whole router through fallback_service instead. A test that only checks refusals passes either way, so test one sign-in that must succeed.
Two plain local connections in one test did not show it, so no regression test covers it. It showed with a stand-in phone through a real tunnel and Cloudflare sending tones both ways.

## Watch out
A Relay with the crew module off answers every crew path with "Not found". The phones list hides a part whose
description is empty. An Android emulator left with the app lock on shows a black screenshot, not a crash.
A new server path the app calls must be added to the crew module's outside list, or it works at church and 404s away. Never tried through a real tunnel or with real Cloudflare audio.
With the tunnel gone it is Cloudflare that answers (status 530, in the same JSON shape as a Relay refusal), so the app must treat gateway statuses as unreachable, or it shows Cloudflare's text and never goes home. Cutting the local link for a test is `adb reverse --remove-all`. The enrollment code is minted from the relay-cloud repo (`npm run codes -- mint`, needs wrangler signed in). Remote talk audio reached the local intercom only while talking but was near silence in a quiet room; hearing on the phone was not checked. iOS not tried.
"Audio could not be closed" after a phone has already hung up is Cloudflare refusing to close tracks of a gone session; with the old connection still up it closes. "Muted a track without a talk lease" comes from each phone publishing open and the server closing it. The iOS build needs apps/mobile/ios/.xcode.env.local to name a Node that still exists.
