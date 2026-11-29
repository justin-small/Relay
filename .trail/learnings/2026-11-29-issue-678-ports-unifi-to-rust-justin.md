---
title: Issue 678 ports UniFi to Rust with the certificate pinned by fingerprint on every connection and the same rows in relay.db
author: Justin
date: 2026-11-29
branch: main
cost: { minutes: 45, tokens: 400000 }
id: l-678a1f0c
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
  - native/relay-core/src/caps.rs
---

## Decided
Issue 678: the UniFi module is a crate (`native/modules/unifi`) written directly against the console's HTTP API, not on fedibtc/unifi-client (its client reads and writes the controller; this one must only ever GET, plus the report and log queries in `READ_POSTS`). Settings are Python's, so config.json loads unchanged; the admin pages (tabs of the Network page), script, styles and permissions stay Python's; the history uses the tables of Python's `0001_wan.sql`, applied by the module under the namespace `unifi`.
A saved fingerprint swaps the public roots for a verifier that accepts any certificate but still checks the handshake signatures, and the connection compares the fingerprint before any request or cookie goes out. An untrusted certificate is read on a second connection that sends nothing.
Core gains only the name `gear.unifi` (`GEAR_UNIFI`); who is on the network is the existing `unifi.presence`.

## Tried and ruled out
Mocks for the console: the fake is a TLS server on loopback with an `rcgen` certificate, and its event stream is a hand-written WebSocket (101, then unmasked text frames).
`regex` for the change-log templates: the three substitutions are Python's regexes and a hand port would drift; `regex` was already in the lockfile.

## Watch out
Python's regexes leave "() " and the spaces around it as three spaces ("changed   today"); the Rust port keeps that, so a test expecting one space is wrong.
`sqlx::query` takes only `&'static str`, so the history's UNION query is a constant, not a `format!`.
Health detail is a `&'static str`: the page, not health, shows the controller's problem and the counts.
In the code: native/modules/unifi, docs/rust-server.md "UniFi (#678)".
