---
title: "A building role only adds, and each route has to opt in to it"
author: Justin
date: 2026-12-21
branch: feature/building-roles-1024
cost: { minutes: 33, tokens: 517524 }
id: l-183e286d
scope: repo
status: active
src: agent
touches:
  - app/migrations/0021_building_roles.sql
  - native/relay-auth/src/db.rs
  - native/relay-auth/src/perms.rs
  - native/relay-auth/src/shared.rs
  - native/relay-auth/src/accounts.rs
  - native/relay-server/src/accounts/request.rs
  - native/relay-server/src/accounts/mod.rs
  - native/relay-server/src/accounts/signin.rs
  - native/relay-server/src/modulehost.rs
  - native/relay-core/src/access.rs
---

## Decided
Roles per building (#1024). The role on the account stays church-wide; a second table only adds permissions for one building. A route opts in by naming every building its request touches; the church-wide role is asked first and only a refusal looks at buildings. A route nobody converted stays church-wide, so forgetting one is safe.
In the code: gate_in in native/relay-core/src/gate.rs; permission@building entries from User::all_permissions.

## Tried and ruled out
Making every permission check take a building: a missed route would then have to guess, and could open to a building-only person.
Testing an API key held by someone below Admin with a building role: no such key can exist, because dropping below Admin deletes the account's keys.

## Watch out
A building role does not grant admin.open or module view pages, so a church-wide Member with a building role can use the API and commands but not the admin web pages. Planning Center, NDI, OBS, REAPER, talkback, screens and recordings are still church-wide.
