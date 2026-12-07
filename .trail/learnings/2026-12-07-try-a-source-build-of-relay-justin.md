---
title: "Try a source build of Relay in its own state folder, so it never opens the installed app's settings and database"
author: Justin
date: 2026-12-07
branch: main
cost: { minutes: 1, tokens: 71031 }
id: l-0b58e6bd
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/paths.rs
---

## Decided
For live testing from a checkout, point RELAY_HOME at a throwaway folder. Without it, and with no config.json in the working directory, a source build uses the same per-user folder as the installed desktop app and would migrate its database.

## Tried and ruled out
The installed app on this Mac was older than the ElevenLabs backend, so it could not be used for the test.

## Watch out
The assistant's built-in browser cannot open the panel by itself: it refuses the self-signed certificate, and only a person can choose to continue. The panel port is not necessarily the one the README names; read the start-up message.

In the code: native/relay-core/src/paths.rs (resolve_config_path). Command, from the repo root: RELAY_HOME=<folder> native/target/debug/relay-server --app-dir app. On this Mac the panel came up on https://localhost:8001/admin. ElevenLabs key field: System > Credentials.
