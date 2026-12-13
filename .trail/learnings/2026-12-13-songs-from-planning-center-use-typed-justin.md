---
title: "Songs from Planning Center use typed lyrics first, then any sheet PDF, because real plans rarely have a labelled lyric sheet"
author: Justin
date: 2026-12-13
branch: propresenter-issues
cost: { minutes: 5, tokens: 336535 }
id: l-fdfc2d24
scope: repo
status: active
replaces: l-bd88e030
src: agent
touches:
  - docs/guide/src/54-propresenter.md
  - native/modules/planning_center/src/client.rs
  - native/modules/propresenter/src/plsongs.rs
  - native/modules/propresenter/src/songparse.rs
  - native/modules/propresenter/tests/plsongs.rs
  - native/modules/propresenter/tests/zz_tomorrow.rs
  - native/modules/propresenter/src/routes_ctl.rs
  - ".github/pull_request_template.md"
---

## Decided
The arrangement's typed lyrics win. Without them a PDF is read: the rendered AttachmentChart::Lyric (songs/{song}/arrangements/{arrangement}/attachments, open via POST .../attachments/{id}/open), a PDF named lyrics, or any other sheet not named chord, with chord rows dropped. Confirmed against a real account on 2026-12-12.

## Tried and ruled out
PDF first: the rendered sheet only exists when lyrics are typed, and it wraps long lines. Lyric-named PDFs only: a church uploads chord sheets named after the song.

## Watch out
Some songs have only a YouTube link and get no slides. Arrangers write notes into lyrics ("Sequence:", "(rep)", "Take out" as a heading). macOS-printed PDFs draw all text inside a form object.

In the code: native/modules/propresenter/src/plsongs.rs, songparse.rs; native/modules/planning_center/src/client.rs (lyric_sheet).
