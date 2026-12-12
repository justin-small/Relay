---
title: A banned word right after an opening quote is removed; an apostrophe only carries a word on after a letter
author: Justin
date: 2026-12-12
branch: main
cost: { minutes: 14, tokens: 106562 }
id: l-c03a7cd4
scope: repo
status: active
src: agent
touches:
  - native/relay-captions/src/redact.rs
  - native/relay-captions/fuzz/fuzz_targets/blocklist.rs
  - native/relay-captions/tests/redact.rs
---

## Decided
Issue 766: remove the word. The streaming filter treats the next piece as part of a word on screen only after a letter or digit, or an apostrophe with a letter or digit before it both in what was said and in what is shown.

## Tried and ruled out
- Looking only at the shown text: the spacing tidy closes the gap in "said ’", so the quote looks like part of "said".
- Looking only at what was said: a removed word leaves a lone apostrophe ("damn'damn" showed the second one).

## Watch out
- The hold still treats apostrophe-joined letters as one word while the matcher treats the apostrophe as a boundary, so "rock'da" + "mn" shows "damn" though one pass removes it. Older than this change; the fuzz target skips it.

In the code: `native/relay-captions/src/redact.rs` (`drain`, `in_word`), skip in `fuzz/fuzz_targets/blocklist.rs` (`inside_word`, checked against the speech).
