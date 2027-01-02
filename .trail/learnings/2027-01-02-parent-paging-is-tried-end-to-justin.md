---
title: "Parent paging is tried end to end on the mock server, which already faked Planning Center, so its Check-Ins side was added there"
author: Justin
date: 2027-01-02
branch: parent-paging-fake
cost: { minutes: 3, tokens: 125523 }
id: l-419b2fc5
scope: repo
status: active
src: agent
touches:
  - native/relay-server/examples/relay-mock/checkins.rs
  - native/relay-server/examples/relay-mock/others.rs
  - native/relay-server/examples/relay-mock/main.rs
  - native/relay-server/examples/relay-mock/devices.rs
  - tests/test_parent_paging_mock_live.py
  - docs/mock-server.md
  - tests/test_parent_paging_live.py
  - native/modules/planning_center/src/client.rs
  - tools/emulators.py
  - native/relay-server/examples/relay-mock/device.rs
---

## Decided
Check-Ins events, rooms and check-ins live in the mock server (`CheckIns::answer` in `native/relay-server/examples/relay-mock/checkins.rs`), because a debug Relay already points Planning Center at it through `RELAY_FAKE_PLANNING_CENTER` and it already fakes ProPresenter. A second fake would need its own way to point Relay at it.
## Watch out
A room's list is cached for 20 seconds and tests may not sleep, so `tests/test_parent_paging_mock_live.py` changes check-ins in a room before anything reads it, otherwise it sees the old list.
The ProPresenter fake only takes a message called MSG1 with the token room, because its trigger route is fixed to that id.
In the code: `native/relay-server/examples/relay-mock/checkins.rs`, `tests/test_parent_paging_mock_live.py`, `docs/mock-server.md`.
