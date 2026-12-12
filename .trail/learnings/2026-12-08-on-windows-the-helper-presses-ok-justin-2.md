---
title: "On Windows the helper presses OK on ProPresenter's import windows, because ProPresenter always asks which library"
author: Justin
date: 2026-12-08
branch: main
cost: { minutes: 6, tokens: 62568 }
id: l-d6180eb8
scope: repo
status: active
replaces: l-d652ea7e
src: agent
touches:
  - app/modules/propresenter/pro7/lyric_slide.bin
  - app/modules/propresenter/static/ppsongs.js
  - docs/helper.md
  - native/modules/propresenter/src/routes_ctl.rs
  - native/modules/propresenter/src/songs.rs
  - native/modules/propresenter/tests/songs.rs
  - native/relay-helper/src/answer_import.ps1
  - native/relay-helper/src/propresenter.rs
  - native/relay-helper/src/quit_propresenter.ps1
  - native/relay-helper/tests/end_to_end.rs
---

## Decided
Justin asked for the helper to answer the window itself (issue 636). ProPresenter 22.1 on Windows shows "Import Presentation" for opened song files even with a library selected, unlike the Mac. One window covers a batch. The helper reads the windows with UI Automation from a hidden PowerShell child, and also presses OK on "Import Warning". Sending works with ProPresenter closed too.
Justin chose (issue 636) to add closing ProPresenter as a real Relay feature, not just a test trick, and to merge it without running it, CI or tests. Windows helpers only; the helper lists the command only there, so the button hides elsewhere.

## Tried and ruled out
Selecting the Default library in ProPresenter first: it still asks. No import preference was found that turns the window off.
Closing ProPresenter for a test by pressing OK on its quit popup through UI Automation, or with Enter: it stays running. A real mouse click on that OK (bring the window forward, move the pointer, click) does quit it.
Merging only the import fixes and leaving closing to a test script: offered as the safer choice, not taken.

## Watch out
Window titles are English. The slide every song is cloned from once carried a video from the exporting computer, which caused an import warning on every song; export a template with no media.
In the code: native/relay-helper/src/answer_import.ps1, app/modules/propresenter/pro7/lyric_slide.bin. To try UI scripts over SSH, run them in the signed-in session with an interactive scheduled task.
Merged untried: the helper command, route and button have never run. It clicks the real mouse on the show computer and refuses if another window covers the quit button. The whole call must finish inside the hub's 30 second limit.
In the code: native/relay-helper/src/quit_propresenter.ps1, POST /api/admin/propresenter/app/quit, app/modules/propresenter/static/ppsongs.js.
