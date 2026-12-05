---
title: "The desktop app only notifies for captions that stop with the show still running, because every other stop was asked for"
author: Justin
date: 2026-12-05
branch: desktop-notifications-window-state
cost: { minutes: 1, tokens: 2772 }
id: l-12961818
scope: repo
status: active
src: agent
touches:
  - native/relay-captions/src/engine.rs
---

## Decided
A native notification covers the server going down and captions dropping unasked. Operator, scheduled and slide-tag stops say nothing, since they all end the show on purpose. So an unasked drop is a restart or switch-on of captions that is refused while the show runs. An unplugged input is reopened by the capture itself and does not count.
One notification per crash loop: the server has to stay up a minute before its next failure is news.

## Tried and ruled out
Using the public health check's running flag alone: it cannot tell a requested stop from a failure. The app runs the server in-process, so it asks the engine directly and no web route changes.

## Watch out
The window-state plugin restores visibility by default, which would show a window started minimized; visibility is left out of its flags. It skips the position of a gone monitor but still restores the size, so an oversized window is shrunk after building.

In the code: Captions::dropped (native/relay-captions/src/engine.rs), desktop/src-tauri/src/notify.rs, desktop/src-tauri/src/geometry.rs.
