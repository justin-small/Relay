---
title: "On Windows the helper presses OK on ProPresenter's import windows, because ProPresenter always asks which library"
author: Justin
date: 2026-12-08
branch: main
cost: { minutes: 16, tokens: 77764 }
id: l-d652ea7e
scope: repo
status: active
src: agent
touches:
  - native/relay-helper/src/propresenter.rs
  - native/relay-helper/tests/end_to_end.rs
  - native/relay-helper/src/answer_import.ps1
  - native/modules/propresenter/tests/songs.rs
  - docs/helper.md
  - app/modules/propresenter/pro7/lyric_slide.bin
  - native/relay-helper/src/main.rs
  - tests/_live.py
  - native/relay-helper/src/protocol.rs
  - native/modules/propresenter/src/ppfile.rs
---

## Decided
Justin asked for the helper to answer the window itself (issue 636). ProPresenter 22.1 on Windows shows "Import Presentation" for opened song files even with a library selected, unlike the Mac. One window covers a batch. The helper reads the windows with UI Automation from a hidden PowerShell child, and also presses OK on "Import Warning".

## Tried and ruled out
Selecting the Default library in ProPresenter first: it still asks. No import preference was found that turns the window off.

## Watch out
Window titles are English. The slide every song is cloned from once carried a video from the exporting computer, which caused an import warning on every song; export a template with no media. The quit confirmation did not close ProPresenter when its OK was pressed by automation.
In the code: native/relay-helper/src/answer_import.ps1, app/modules/propresenter/pro7/lyric_slide.bin. To try UI scripts over SSH, run them in the signed-in session with an interactive scheduled task.
