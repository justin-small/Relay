---
title: A later ProPresenter signage tag replaces earlier picks on the screens it covers
author: Justin
date: 2026-12-23
branch: fix/propresenter-audit
cost: { minutes: 18, tokens: 493719 }
id: l-5129fe00
scope: repo
status: active
src: agent
touches:
  - native/modules/propresenter/src/follower.rs
  - native/modules/propresenter/src/slidetags.rs
  - native/modules/propresenter/src/lib.rs
  - native/modules/propresenter/src/view.rs
  - native/modules/propresenter/src/lobby.rs
  - native/modules/propresenter/src/client.rs
  - native/modules/propresenter/src/control.rs
  - native/modules/propresenter/src/signagesync.rs
  - native/modules/propresenter/src/signagetags.rs
  - native/modules/planning_center/src/lib.rs
---

## Decided
The latest tag wins: a group or all-screens tag replaces earlier single-screen picks, and resuming one screen takes it out of a wider pick. A captions or service view put on a wider set cannot be lifted from one screen, so the resume says it is still up. The old "a screen's own beats its group's" held regardless of order, which left screens showing the wrong thing while the tag said it worked.

In the code: native/modules/propresenter/src/signagetags.rs
