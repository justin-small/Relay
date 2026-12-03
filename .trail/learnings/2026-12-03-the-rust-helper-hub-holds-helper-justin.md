---
title: The Rust helper hub holds helper sockets only when no Python app runs behind the server
author: Justin
date: 2026-12-03
branch: rust-helper-hub-762
cost: { minutes: 6, tokens: 292181 }
id: l-c778e54c
scope: repo
status: active
src: agent
---

## Decided
Issue 762: the helper hub is core in the Rust server, with the same saved helpers as Python, so a paired helper stays paired. It is served only with no app behind the server: a helper holds one socket, and the app's modules would not see one held by the server. Calls are written to the socket through a cloneable sending half, not through the handler's loop, so a busy reader cannot block a send.

## Tried and ruled out
cargo mutants with its default copy of the workspace: it copies only the Cargo workspace, and the ProPresenter crate includes files from the Python app folder, so the unmutated build fails. Use the in-place option and run nothing else meanwhile.

## Watch out
The websocket helper keeps its own copy of the outgoing queue, so a handler that merely returns does not close the socket; close it explicitly.

In the code: native/relay-server/src/helperhub.rs, src/web/ws.rs (Sender, serve), app.rs (upstream.is_none), tests/helperhub.rs. `cargo mutants --in-place -p relay-server -f relay-server/src/helperhub.rs`.
