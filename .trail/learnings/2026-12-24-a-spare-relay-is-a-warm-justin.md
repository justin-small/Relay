---
title: "A spare Relay is a warm copy that a person switches to, never automatic failover"
author: Justin
date: 2026-12-24
branch: main
cost: { minutes: 7, tokens: 266459 }
id: l-ca0d6ff7
scope: repo
status: active
src: agent
touches:
  - docs/spare-server.md
  - native/relay-server/src/net/announce.rs
  - native/relay-server/src/modulehost.rs
  - native/relay-config/src/secretbox.rs
  - firmware/relay-display/main/discovery.cpp
  - native/relay-server/src/dbbackup.rs
  - native/relay-config/src/backup.rs
  - native/relay-server/src/net/tls.rs
  - apps/mobile/src/data/relay.ts
  - firmware/relay-display/main/discovery_format.h
---

## Decided
Issue 1136 (design only, nothing built; Claude's proposal, not yet reviewed by Justin). Two computers, one active and one standby. The spare keeps the same announced name, id and private key, so panels that use discovery and phones that pin the key can follow it without new firmware. It also takes the main computer's at-rest key, because modules keep sealed values inside the database that core cannot list and seal again. A number that rises at each takeover settles which one steps down.

## Tried and ruled out
Automatic failover: two computers alone cannot tell a dead main from a cut cable, and two active Relays both drive the gear. A shared network folder: the database's WAL mode does not work over one. A floating IP address: needs administrator rights and can cut the spare off. Restoring the nightly backup: up to a day old, and it holds only the database.

## Watch out
A network cut plus a takeover can still leave both active until they meet again. An older Relay does open a newer database, with a logged warning that data may be lost. The phone invite's .local name comes from the host name while Relay announces its saved name; when they differ the phone cannot find Relay again (read in the code, not reproduced). Client takeover times come from reading the code, not measuring.

In the code: docs/spare-server.md; native/relay-server/src/net/announce.rs; local_name in native/relay-server/src/modulehost.rs; native/relay-config/src/secretbox.rs; firmware/relay-display/main/discovery.cpp. Build issues 1194 to 1199, hardware test 1174.
