---
title: "Planning Center's printed lyric sheet is a virtual attachment on the song's arrangement, not on the plan item"
author: Justin
date: 2026-12-13
branch: propresenter-issues
cost: { minutes: 42, tokens: 955564 }
id: l-bd88e030
scope: repo
status: active
src: agent
touches:
  - native/relay-server/tests/pages/admin.html.437a21fa51.json
  - native/relay-server/tests/pages/admin.html.87810e6656.json
  - native/relay-server/tests/pages/admin.html.c71b11295c.json
  - native/relay-server/tests/pages/admin.html.ca3e7a5b01.json
  - native/relay-server/tests/pages/propresenter__crew.html.1.json
  - docs/guide/src/54-propresenter.md
  - native/modules/planning_center/src/client.rs
  - native/modules/planning_center/tests/publishing.rs
  - native/modules/propresenter/src/plsongs.rs
  - native/modules/propresenter/src/songparse.rs
---

## Decided
The sheet is listed at songs/{song}/arrangements/{arrangement}/attachments with pco_type AttachmentChart::Lyric and an id like lyric_chart-{arrangement}; POST .../attachments/{id}/open returns a short-lived attachment_url. The plan item's list is only a fallback for uploaded PDFs. Why: songs are built from that sheet (#631).

## Tried and ruled out
The plan item's attachment list first. The published OpenAPI spec does not mention the chart pco_type at all; it came from third-party projects on GitHub (jbolabs/pcobooster research notes).

## Watch out
Not yet tried against a real Planning Center account. The id is not digits, so the usual id validator rejects it.

In the code: native/modules/planning_center/src/client.rs (songs, lyric_sheet).
