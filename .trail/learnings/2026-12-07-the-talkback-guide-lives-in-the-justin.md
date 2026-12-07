---
title: "The Talkback guide lives in the README where the module's help link points, and its screenshots use made-up state on a throwaway server"
author: Justin
date: 2026-12-07
branch: main
cost: { minutes: 7, tokens: 153032 }
id: l-9503cb44
scope: repo
status: active
src: agent
touches:
  - app/modules/crew/static/chat.js
  - app/modules/planning_center/static/pcrundown.js
  - app/modules/planning_center/templates/admin.html
  - app/modules/talkback/static/viewer.js
  - app/static/admin.js
  - app/static/rundown.css
  - app/static/rundown.js
  - app/templates/admin.html
  - app/templates/rundown.html
  - docs/modules.md
---

## Decided
Issue 100: one guide, in the README, because the module's help link already pointed at a Talkback heading that did not exist. Justin said to leave panels and TTS out, so the keyword alert example flashes a browser screen.
## Tried and ruled out
A second copy as a user guide chapter: two texts to keep in step.
## Watch out
Taking screenshots showed that the shared button, label and row styles drew controls the page had marked hidden; the shared stylesheet now makes hidden win. No mic or key is needed for screenshots: change the admin state and the reading feed in the browser's request routing.
In the code: README.md "## Talkback", app/static/components.css ([hidden]), docs/guide/images/talkback-*.png
