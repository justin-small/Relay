---
title: "A refused request's small body is read before answering, or the kept-alive connection drops"
author: Justin
date: 2026-12-05
branch: tests-live-harness-663
cost: { minutes: 111, tokens: 1524127 }
id: l-9b0f53ba
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/harden/layer.rs
  - native/modules/ndi/tests/render.rs
  - native/modules/ndi/tests/outputs.rs
  - native/relay-links/tests/links.rs
  - native/modules/propresenter/tests/follower.rs
  - native/modules/audio_mixers/tests/desks.rs
  - tests/test_rust_audio.py
  - tests/run_all.py
  - tests/test_audiobus.py
  - tests/test_rust_hardening.py
---

## Decided
The hardening layer reads a body of up to 64 KB before the request is routed, so a refusal or a 404 leaves nothing unread.
One test runs the Rust server alone and the app alone with the same config and accounts, and compares every shared route's status, refusal and JSON shape. Meant differences are listed with a reason.
In native/modules/blackmagic/src/routes.rs each method is gated on its own and the gated routers are merged, because a gate only wraps the methods it is given.
The Rust server's own redacted config now carries every module's defaults, switch and view, because without the Python app a Viewer was sent raw module settings, including the Planning Center app ID. The module trait has a public() view for this; this replaces the issue 724 choice to leave module views to the app, which was made only because that method did not exist. The server also drops secret fields and blanks anything still sealed, so a module that forgets its view cannot leak one.
Closing an NDI output hung now and then: a thread sending without a pause holds the read lock for a whole paced frame and takes it again at once, so close never got the write lock. Close now sets a flag first and send refuses before locking. The name of an output another module registered is also freed inside close, not in a spawned task, so it can be registered again at once.

## Tried and ruled out
The live tests failing with "Server disconnected" looked like flakes. They were hyper closing a connection whose request body nobody read, and the client reusing it.
Moving every TestClient file over: most read the app's own state. A shrink-only baseline holds the rest.
Running it alongside other tests: it switches every module on at its default port, so another test lost the Crew join port. It runs on its own.
Writing manage(put(a)).delete(b) failed: the delete handler answered anyone, signed in or not, because it was added after the gate. It shipped that way for removing a Blackmagic device.
Dropping every field named in secret_settings: lighting keeps a list sealed there that the page needs, so only string values are dropped.
Taking the hang for a slow test or an NDI runtime fault: a stack sample of a hung run showed close waiting in the lock itself.

## Watch out
In the code: native/relay-server/src/harden/layer.rs (HELD_MAX). Larger and upgrade requests are still streamed.
Make the accounts before the signed-out walk, which posts to sign-in forms and trips the lock-out. Raise the rate limit.
In the code: tests/test_parity_live.py, ALONE in tests/run_all.py.
In the code: gate(&h, perm, put(a)).merge(gate(&h, perm, delete(b))). Add a refused-user assert for every method, because a test of one method says nothing about the other.
With the NDI runtime installed on a developer Mac, the NDI loopback test that closes an output under a sending sender sometimes hangs past the 10 second limit; CI has no runtime, so it never runs there.
In the code: native/relay-server/src/settings_routes.rs (ModuleViews, core_blocks), native/relay-core/src/module.rs (Module::public), native/modules/ndi/tests/loopback.rs.
It shows only with the NDI runtime installed, so CI never sees it. Running the test binary on its own did not reproduce it; nextest stress runs did.
In the code: native/relay-ndi/crates/relay-ndi/src/send.rs, native/modules/ndi/src/hooks.rs, native/modules/ndi/tests/loopback.rs.
