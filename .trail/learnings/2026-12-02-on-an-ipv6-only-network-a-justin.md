---
title: "On an IPv6-only network a private address comes back looking public, so the link check reads the address inside the translation prefix"
author: Justin
date: 2026-12-02
branch: main
cost: { minutes: 6, tokens: 45417 }
id: l-ddf6febc
scope: repo
status: active
src: agent
touches:
  - app/modules/signage_web/links.py
  - native/modules/signage_web/src/check.rs
---

## Decided
The signage link check judges an address written as digits as written, and for IPv6 answers finds the network's NAT64 prefix (RFC 7050, plus the well-known one) and judges the IPv4 address held inside it. Done the same in both servers.

## Tried and ruled out
- Trusting the standard "is global" test: on a phone hotspot a LAN address resolved to a global IPv6 address and passed.
- Refusing any IPv6 address whose last bytes look like a private IPv4: ordinary public addresses would be refused.

## Watch out
- A test of a private address that goes through the real resolver depends on the network the machine is on; hand the check its own resolver.
- A network that translates but does not answer ipv4only.arpa is still only covered for the well-known prefix.

In the code: app/modules/signage_web/links.py (public_host, nat64_prefixes), native/modules/signage_web/src/check.rs (is_public_on).
