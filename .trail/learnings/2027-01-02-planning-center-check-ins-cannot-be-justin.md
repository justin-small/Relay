---
title: "Planning Center Check-Ins cannot be written through its API, so test rooms and check-ins are made by hand or faked"
author: Justin
date: 2027-01-02
branch: main
cost: { minutes: 1, tokens: 946 }
id: l-d28470c5
scope: repo
status: active
src: agent
---

## Decided
Test events, rooms and check-ins are made in Planning Center's own web pages or a station, because the API cannot create them. Adding and removing them in automated runs needs a fake, otherwise nothing can drive those changes. The live read check is `tools/check_checkins.py` (`get_all`).
## Tried and ruled out
Creating them through the API, because the published Check-Ins description has only GET operations on its 171 paths.
## Watch out
Read from the published description, not tried with a write on a live account, so a hidden write route cannot be ruled out.
In the code: `tools/check_checkins.py` reads `planningcenter-test.env`; description at https://api.planningcenteronline.com/check-ins/v2/open_api/2025-05-28.
