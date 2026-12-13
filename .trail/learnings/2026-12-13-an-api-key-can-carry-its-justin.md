---
title: "An API key can carry its own permissions, chosen when it is made, never more than its owner holds"
author: Justin
date: 2026-12-13
branch: command-center-mcp
cost: { minutes: 86, tokens: 2918754 }
id: l-4e37aa8f
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/commands.rs
  - native/relay-auth/src/db.rs
  - native/relay-auth/schema.sql
  - native/relay-auth/src/perms.rs
  - native/relay-auth/src/shared.rs
  - native/relay-server/src/accounts/mod.rs
  - native/relay-auth/src/tokens.rs
  - native/relay-server/src/accounts/me.rs
  - app/static/users.js
  - native/relay-server/src/app.rs
---

## Decided
Issue 494 asks for outside AI apps to sign in with a Relay API key that has its own permissions, so a key may now be given a chosen subset of its owner's permissions.
A tool that needs a yes asks through the MCP client's elicitation; a client without it waits while the person answers on the Command Center page, signed in with a browser session.

## Tried and ruled out
Keeping permissions fixed per kind of key (the earlier choice): an AI client would then get everything its owner can do.
A confirm token carried in a second tool call: the model carries it, so the model could confirm itself.

## Watch out
The owner's current permissions still bound the key: losing a permission takes it from the key too.

In the code: native/relay-auth/src/tokens.rs create_scoped_token, app/migrations/0019_api_token_scopes.sql.
The approval routes refuse any request with an Authorization header. A read-back path must be a GET that answers, and every changing command needs one; tests/test_commands.py checks both.

In the code: native/modules/mcp/src/routes.rs, native/modules/mcp/src/run.rs, relay_core::commands Command::reads.
