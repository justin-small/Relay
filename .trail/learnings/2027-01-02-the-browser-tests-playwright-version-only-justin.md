---
title: "The browser tests' Playwright version only moves with the e2e package that pins it"
author: Justin
date: 2027-01-02
branch: chore/dependency-updates-2027-01
cost: { minutes: 3, tokens: 16289 }
id: l-82e487ac
scope: repo
status: active
src: agent
touches:
  - tests/e2e/package.json
---

## Decided
Upgrade playwright-core in the browser tests only together with the e2e web package that pins it.
## Tried and ruled out
Bumping playwright-core alone (2027-01-02): npm installed two copies, the browser that got installed did not match the one the tests launch, and all but no test could start a browser. npm reported nothing wrong.
## Watch out
The type check still passes, so only running the browser tests shows it.
In the code: tests/e2e/package.json, playwright-core beside @e2e-dev/web; tracked in issue 1299.
