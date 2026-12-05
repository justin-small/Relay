---
title: "Only Blackmagic loses settings on upgrade from Python, and bringing them back needs a new core capability"
author: Justin
date: 2026-12-05
branch: cutover-665
cost: { minutes: 1, tokens: 1267 }
id: l-d674cb46
scope: repo
status: active
src: agent
touches:
  - native/modules/ndi/src/router.rs
  - native/relay-server/src/network_routes.rs
  - native/modules/blackmagic/src/settings.rs
  - native/relay-core/src/routes.rs
  - native/relay-show/src/gear.rs
---

## Decided
Blackmagic is the one module found whose old settings the Rust server does not bring back, because NDI and the network map do their own one-off move. Look at it alone for this problem.
In the code: native/modules/ndi/src/router.rs `migrate` (do not trust its header comment that the move stayed in Python), native/relay-server/src/network_routes.rs `import_legacy`.

## Watch out
A module can reach channels, routes and presets through core but not gear, ports or cables, so reading the old rows or copying them back both need a new core capability.
Default names such as "Switcher" can be saved into config.json by the Rust Blackmagic page, so they must not overwrite the names held on gear.
The old Python can be read with the Read tool in an older worktree beside the repo, after checking its files match tag python-final; the search hook refuses git show on code.
In the code: native/modules/blackmagic/src/settings.rs, native/relay-core/src/routes.rs, native/relay-show/src/gear.rs.
