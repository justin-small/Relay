---
title: At large text the phone app stacks time above words instead of relying on row wrapping
author: Justin
date: 2026-12-21
branch: crew-app-chat-safety
cost: { minutes: 18, tokens: 176300 }
id: l-f288abd0
scope: repo
status: active
src: agent
touches:
  - app/modules/crew/migrations/0016_chat_safety.sql
  - app/modules/crew/static/chat.js
  - app/modules/crew/static/crewadmin.js
  - app/modules/crew/templates/admin.html
  - app/modules/crew/templates/chat.html
  - apps/mobile/APP_REVIEW.md
  - apps/mobile/README.md
  - apps/mobile/src/data/demo.ts
  - apps/mobile/src/data/types.ts
  - apps/mobile/src/screens/ChatScreen.tsx
---

## Decided
At large Dynamic Type the phone app stacks a time above its words, chosen from the font scale, so words never break mid-word in a two-column iPad layout.

## Tried and ruled out
Letting the row wrap (flexWrap with an auto or percentage basis on the words): rebuilt and launched at accessibility-large on the iPad, the Home rows never wrapped. Why is not known; a wrapping heading row elsewhere in the app works.

## Watch out
Changing the text size while the app runs does not lay it out again: relaunch before judging a screen. Check large text on a two-column screen, where the columns are narrowest.

In the code: apps/mobile/src/screens/HomeScreen.tsx (Line).
