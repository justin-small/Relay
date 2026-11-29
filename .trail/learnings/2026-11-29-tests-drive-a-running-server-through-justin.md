---
title: "Tests drive a running server through one harness, and a test that needs the app's own state stays in process until the app goes"
author: Justin
date: 2026-11-29
branch: live-server-tests-663
cost: { minutes: 33, tokens: 298161 }
id: l-9583938d
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
  - tests/_live.py
  - tests/test_alerts.py
  - tests/test_alerts_live.py
  - tests/test_audit.py
  - tests/test_audit_live.py
  - tests/test_auth.py
  - tests/test_auth_live.py
  - tests/test_credentials_live.py
  - tests/test_crew.py
---

## Decided
Issue 663: tests/_live.py starts the app and the Rust server on free ports in a throwaway home and gives httpx clients through the real sockets and TLS. A test written against it checks a route on either side of the Python/Rust line. The Python originals stay, each noting its live twin, for what only the app's state can show; they go with the app in #665.

## Tried and ruled out
Moving whole TestClient files over: most read the app's tables, hashes, moved clocks and fake plan data, so only the HTTP half ports. Tests that feed fake Planning Center data (crew people, checklist plans, call times) wait for a fake Planning Center server.

## Watch out
In the code: tests/_live.py. The sign-in rate limit (6 a minute) and the 5-failure lock-out are per address and last a while, so the harness raises the rate limit and a test that fails sign-ins runs that section last. A new account has a temporary password and must change it before it signs in normally. The module switch route is still the app's, so a test that switches a module on calls restart_server(). Bandit (app/audiobus_remote.py B310) and gitleaks fail on main already.
