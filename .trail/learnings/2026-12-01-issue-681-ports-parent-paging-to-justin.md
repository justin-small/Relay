---
title: "Issue 681 ports Parent paging to Rust, reaching Planning Center and ProPresenter through two narrow capabilities"
author: Justin
date: 2026-12-01
branch: main
cost: { minutes: 16, tokens: 546753 }
id: l-a0c4da68
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/caps.rs
  - docs/rust-server.md
---

## Decided
Issue 681: Parent paging is a crate (`native/modules/parent_paging`). It reaches Planning Center and ProPresenter only through two new core capabilities, `plan.checkins` (a read limited to plain /check-ins paths) and `propresenter.messages` (limited to /v1/message paths), each offered by its module while it is on. A failure crosses as a short kind and the module writes its own fixed sentence. The room page is panel-only through `panel_prefixes`, so the server's port gate now adds every Rust module's panel prefixes (`Registry::all_panel_prefixes`) to the app's.

## Tried and ruled out
Adding the request's local port to core to refuse the viewer port inside the handler: the server's gate already refuses panel prefixes, but only took the app's list, so extending that list was the smaller fix.
Mocks: the Planning Center and ProPresenter capabilities are tested against loopback servers; the module's own tests answer the two capabilities from a table.

## Watch out
Python's `clean_stored` cuts a name at its limit and can leave a trailing space; it is kept so config.json reads the same, so cleaning twice is not always cleaning once at the limit.
A bad `mode` in a settings save becomes the default (`queue`), not the old mode, because the merged settings are cleaned.
The module switch route is still the app's: a live test restarts the Rust server to see the switch.
In the code: native/modules/parent_paging, native/relay-core/src/caps.rs (PLAN_CHECKINS, PRO_MESSAGES), native/modules/propresenter/src/messages.rs, relay-server/src/app.rs, docs/rust-server.md "Parent paging (#681)".
