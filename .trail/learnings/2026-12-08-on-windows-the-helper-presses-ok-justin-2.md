---
title: "On Windows the helper presses OK on ProPresenter's import windows, because ProPresenter always asks which library"
author: Justin
date: 2026-12-08
branch: main
cost: { minutes: 3, tokens: 11093 }
id: l-d6180eb8
scope: repo
status: active
replaces: l-d652ea7e
src: agent
touches:
  - app/modules/propresenter/pro7/lyric_slide.bin
---

## Decided
Justin asked for the helper to answer the window itself (issue 636). ProPresenter 22.1 on Windows shows "Import Presentation" for opened song files even with a library selected, unlike the Mac. One window covers a batch. The helper reads the windows with UI Automation from a hidden PowerShell child, and also presses OK on "Import Warning". Sending works with ProPresenter closed too.

## Tried and ruled out
Selecting the Default library in ProPresenter first: it still asks. No import preference was found that turns the window off.
Closing ProPresenter for a test by pressing OK on its quit popup through UI Automation, or with Enter: it stays running. A real mouse click on that OK (bring the window forward, move the pointer, click) does quit it.

## Watch out
Window titles are English. The slide every song is cloned from once carried a video from the exporting computer, which caused an import warning on every song; export a template with no media.
In the code: native/relay-helper/src/answer_import.ps1, app/modules/propresenter/pro7/lyric_slide.bin. To try UI scripts over SSH, run them in the signed-in session with an interactive scheduled task.
