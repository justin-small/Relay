---
title: "In front.py the modules registry and the modules package are different things, and the audio route calls broke on the wrong one"
author: Justin
date: 2026-11-28
branch: main
cost: { minutes: 22, tokens: 151817 }
id: l-33260c69
scope: repo
status: active
src: agent
touches:
  - tools/stress.py
  - app/front.py
  - tests/test_front.py
---

## Decided
The routes the Rust server calls (providers, apply, read, rename) import the package (`from . import modules as registry`) because `using` and `using_all` are package functions. The captions-outside call keeps the Registry instance (`from .modules import modules`) because `pills()`, `health_states()` and `status()` are its methods.

## Tried and ruled out
Switching every import in that file to the package: it broke captions-outside, which needs the instance.

## Watch out
`from .modules import modules` gives the Registry object, which has no `using_all`; behind the Rust server with `--rust-audio` this was an AttributeError on every route-providers call. `tools/stress.py --rust` found it; the Python tests never ran it.

In the code: app/front.py (_route_apis, route_providers, gear_rename), tests/test_front.py "the server asks which modules apply routes".
