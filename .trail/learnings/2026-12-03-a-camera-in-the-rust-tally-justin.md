---
title: "A camera in the Rust tally shows its core channel's name, and core channels are offered with or without the Rust audio bus"
author: Justin
date: 2026-12-03
branch: rust-core-channels
cost: { minutes: 8, tokens: 168851 }
id: l-0f4fc675
scope: repo
status: active
src: agent
---

## Decided
Issue 753: core channels were already in Rust with the audio bus; what was missing was offering them without it. The server now holds them whenever the database has the channel tables. Names reach the tally by being handed over on a short timer, and the module copy is re-read after about a second, because the app behind the server writes the same tables and the in-memory write counter never sees those writes. This replaces the earlier "not ported" state of a camera's channel link.

## Tried and ruled out
Relying on the registry's write counter alone: a rename made in the app would never reach the Rust screens. Having the tally crate read the database: it holds no channels, the server hands names over.

## Watch out
A module learns channel refs only after core has recorded its channels, which happens after it first publishes, so it must publish again when the refs change. Channels are recorded by the Rust server only with no app behind it.
In the code: ChannelList (relay-server/src/modcaps.rs), tally::follow_names, ChannelCatalog::refs, Blackmagic read_channel_refs.
