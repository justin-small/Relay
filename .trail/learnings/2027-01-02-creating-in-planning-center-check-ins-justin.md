---
title: "Creating in Planning Center Check-Ins through the API was refused for an Editor account, though the published description lists no writes"
author: Justin
date: 2027-01-02
branch: main
cost: { minutes: 2, tokens: 2676 }
id: l-0d2a4ca7
scope: repo
status: active
replaces: l-d28470c5
src: agent
---

## Decided
Do not call the API read-only, because create routes for events, locations and check-ins exist: they answer 403 "cannot create" rather than not found. Test data is made in Planning Center's own pages until a higher permission is shown to work. The live read check is `tools/check_checkins.py` (`get_all`).
Make Check-Ins test data with "Add check-ins" on the `Justin-test` event, because each person got a security code that `tools/check_checkins.py` (`get_all`) read back, although the dialog says it prints no labels.

## Tried and ruled out
Sending an empty POST as an Editor, because it creates nothing: all three answered 403.

## Watch out
An Administrator token has not been tried, so the refusal may be permission or may be for everyone.
In the code: `tools/check_checkins.py` reads `planningcenter-test.env`.
The Time list in that dialog stays empty without an event time, because check-ins attach to one. The form refuses a hide time earlier than the start time.
In the code: `tools/check_checkins.py`.
