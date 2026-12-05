---
title: "Blackmagic keeps names, notes, cables and presets in core's registries again, so upgraded installs see their setup"
author: Justin
date: 2026-12-05
branch: cutover-665
cost: { minutes: 26, tokens: 719139 }
id: l-8456fe36
scope: repo
status: active
replaces: l-255c393c
src: agent
touches:
  - native/relay-core/src/gear.rs
  - native/relay-server/src/gearcap.rs
  - native/relay-show/src/gear.rs
  - native/relay-core/src/lib.rs
  - native/relay-server/src/lib.rs
  - native/relay-server/src/app.rs
  - native/modules/blackmagic/src/book.rs
  - native/modules/blackmagic/src/lib.rs
  - native/modules/blackmagic/src/service.rs
  - native/modules/blackmagic/src/routes.rs
---

## Decided
Justin, 2026-12-05 (issue 665): the Rust Blackmagic module reads and writes core's gear, port, cable and preset tables as Python did, rather than copying those rows back into config.json. Python had moved them out of config.json, so after the upgrade the page showed none of them. Core now offers modules a gear capability, because core may not name a module.
Nothing changed yet; found by reading the code in an audit on 2026-12-05, not reproduced. The report call on the routes capability replaces everything the module has, with no gear and no key prefix. Only the gear feed, which the server reads every few seconds, can limit "no longer reported" to one device.
Audio Mixers and OBS no longer report channels to the routes capability. They send one group per connected device on the gear feed, limited to that device's key prefix, and the server makes the group's gear (a desk) when no ports group did. A Videohub channel renamed on the Network page now goes to the router, as in Python. Why: the routes report replaces a whole module's channels, so one device that was off marked the others missing and cleared a desk's gear link. Justin asked for all the audit gaps fixed.

## Tried and ruled out
Moving the rows back into config.json: it would leave two homes for one name and the Network page would drift from the Blackmagic page.
Adding scoping to the routes report: a second path writing the same channels; it also made the channel number flip.

## Watch out
Releases of the Rust server from before this wrote names and notes to config.json; they move to core on the next read, where a default name never replaces a typed one. A device order set on the page in such a release is lost to the gear's order. The module's own tests offer no gear capability, so they only cover the config.json fallback; the upgrade is covered by a live test that seeds rows as Python left them. Under plain cargo test two netsock tests can share a temp folder and fail; nextest is fine.
In the code: native/relay-core/src/gear.rs, native/relay-server/src/gearcap.rs, native/modules/blackmagic/src/book.rs, tests/test_blackmagic_upgrade_live.py, native/relay-server/tests/netsock.rs.
Audio Mixers lists only connected desks and OBS lists nothing for a computer that has not answered since the restart, so their other channels can turn missing. Audio Mixers also never records a desk as equipment, so a sync clears the equipment link an upgraded install had; that part was put off on purpose when it was ported, before core offered modules a gear capability.
In the code: native/relay-audio/src/channels.rs (sync, report), native/relay-server/src/network_routes.rs (record), native/modules/audio_mixers/src/service.rs (report, gear_list), native/modules/obs/src/service.rs (report_channels).
Two desks at one address are not joined to the box at that address. Not run against a real desk, OBS or Videohub.

In the code: record() in native/relay-server/src/network_routes.rs; gear_list in audio_mixers; channel_groups in obs.
