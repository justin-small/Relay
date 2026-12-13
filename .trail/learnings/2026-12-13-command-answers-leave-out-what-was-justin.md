---
title: "Command answers leave out what was said in the room, so speech can never steer the AI"
author: Justin
date: 2026-12-13
branch: main
cost: { minutes: 5, tokens: 203134 }
id: l-5c7e700d
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/commands.rs
  - native/modules/mcp/src/routes.rs
  - native/modules/mcp/src/chat.rs
  - native/relay-server/tests/command_center.rs
  - tests/test_mcp.py
  - native/modules/talkback/src/commands.rs
  - native/modules/talkback/tests/talkback.rs
  - docs/modules.md
  - native/modules/mcp/src/tools.rs
  - native/relay-server/src/commands.rs
---

## Decided
Issue 326. Most of it came with the Command Center work; what was left was a leak. Talkback commands read the talkback page back to the model, transcript included, so speech in the room could steer it. A command now names the fields holding spoken words and they are removed from everything it hands back.
Refusals from bad arguments, a missing AI key and rate limits are now in the audit log; rate limits once a minute per person so a looping client cannot fill it.
## Watch out
Any new command whose route answers with what was said must name those fields, or the words reach the model. Nothing checks this automatically.
In the code: Command::heard in native/relay-core/src/commands.rs, native/modules/talkback/src/commands.rs.
