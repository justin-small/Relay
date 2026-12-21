---
title: "SQL is linted with SQLFluff, and already-applied migrations may be reformatted because only their version is recorded"
author: Justin
date: 2026-12-21
branch: main
cost: { minutes: 7, tokens: 162814 }
id: l-e8c56357
scope: repo
status: active
src: agent
touches:
  - app/migrations/0003_audit_log.sql
  - native/relay-auth/schema.sql
  - app/migrations/0005_alert_history.sql
  - app/migrations/0008_screens_places.sql
  - app/migrations/0009_devices.sql
  - app/migrations/0011_gear_racks.sql
  - app/migrations/0012_ports.sql
  - app/migrations/0013_cables.sql
  - app/migrations/0014_channels.sql
  - app/migrations/0015_routes.sql
---

## Decided
Justin had SQLFluff set up, tuned for the column-aligned schema style, then had every finding fixed (2026-12-21). Reformatting applied migrations was judged safe: the database records each migration by name, with no checksum, so an edited file is not re-run.

## Tried and ruled out
Renaming columns that are SQL keywords: that changes the schema, so each one is silenced on its line instead.

## Watch out
Data-moving migrations only run once on real installs, so a lint autofix there must not change what they do. SQL written inside Rust strings is not linted. CI does not run the linter.

In the code: `.sqlfluff`, `.sqlfluffignore`; `sqlfluff lint .` (installed with `uv tool install sqlfluff`); `-- noqa: RF04`; `schema_migrations`.
