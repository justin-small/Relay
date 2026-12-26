---
title: "Emulators reach a development Relay through adb reverse, and TV kiosk mode depends on the TV"
author: Justin
date: 2026-12-24
branch: android-signage-app
cost: { minutes: 101, tokens: 1100120 }
id: l-e36900b1
scope: repo
status: active
src: agent
touches:
  - native/modules/talkback/tests/talkback.rs
  - app/modules/signage/static/signage.js
  - apps/signage-android/app/src/main/java/com/relay/signage/MainActivity.kt
  - ".github/workflows/signage-apps.yml"
  - apps/signage-apple/RelaySignage/Logic.swift
  - apps/signage-apple/RelaySignage/Http.swift
  - apps/signage-apple/RelaySignage/Cache.swift
  - apps/signage-apple/RelaySignage/Finder.swift
  - apps/signage-apple/RelaySignage/Settings.swift
  - apps/signage-apple/RelaySignage/Proxy.swift
---

## Decided
Test the Android signage app on an emulator by passing Relay's signage port through adb and typing 127.0.0.1. Kiosk mode is documented as working only where Android allows a device owner; other TVs use power-on start plus a PIN.
The signage player avoids CSS that old TV browsers lack. Android 8 devices whose web engine was never updated run Chrome 69, where the `inset` shorthand (Chrome 87) is ignored, so every layer was zero-sized and the screen stayed black while Relay reported items as playing.
In the code: `top/right/bottom/left` in `app/modules/signage/static/player.js` and in `player_page` in `native/modules/signage/src/routes.rs`; a test in `native/modules/signage/tests/signage.rs` refuses `inset:`.
The hardening policy silently broke two signage features: live views (captions, service rundown) and web pages with a reachability check were black in every browser. The captions screen page on the viewer port may be framed from any port of the name it was opened at, and a signage page may connect to the sites it may frame. The operator panel is left out on purpose, so nobody can overlay its buttons.
In the code: `x-relay-framed-by: own-ports` set by `/screen` in `native/relay-server/src/viewer.rs`, read in `harden/layer.rs`; `any_port_of` in `harden/csp.rs`.

## Tried and ruled out
The emulator's usual name for its host, 10.0.2.2: Relay answers 421 to a name that is not one of its own addresses, on purpose. Setting the app as device owner on the Android 16 TV image: it lacks the device_admin feature and refuses. The same command worked on the phone image, locked the app, survived a restart, and closed from the app's menu.
Gradle's build cache: it kept an old launcher icon after the icon's folder moved, so it is off.
Changing the player's HTML template: it had no effect even after rebuilding the server, because that file is an unused leftover. The page's markup is a string in the Rust route.
In the code: the leftover is `app/modules/signage/templates/player.html`.
Allowing any site to frame the captions page: any website could then embed it. Keeping X-Frame-Options beside the policy: it cannot name another port.

## Watch out
In Ubuntu on desktop-3f the server builds only with clang 21, and four Rust tests fail there for reasons outside signage: three expect a write to be refused, which root never is, and one talkback test compares a clock time through a rounded number.
In the code: `apps/signage-android/app/src/main/java/com/relay/signage/Kiosk.kt`, `apps/signage-android/gradle.properties`, `native/modules/talkback/tests/talkback.rs`; adb reverse tcp:8090 tcp:8090; CC=clang-21 CXX=clang++-21; pm list features shows android.software.device_admin.
"Now playing" reports do not prove a picture is visible. On an old device, check element sizes through the web view's inspector (debug builds, `adb forward` to `webview_devtools_remote_<pid>`).
A web page with no background of its own shows black text on the player's black, in any browser.
Content policy sources have no way to write an IPv6 address, so a screen opened by one cannot show live views; use a name or an IPv4 address. Header tests alone miss this kind of break: open a real screen in a browser.
