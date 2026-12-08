# AGENTS.md

Instructions for AI coding agents working in `ios/RelayCrew`. Humans: see [`README.md`](README.md).
If you are working from the monorepo root, also follow the root [`AGENTS.md`](../../AGENTS.md) — in particular,
use `trail ask "<query>" --in ios/RelayCrew --source`, `trail skeleton`, and `trail grep --in ios/RelayCrew` before
opening Swift files wholesale.

## Current app state

`RelayCrew` is currently a **SwiftUI visual prototype** backed by an in-memory `DemoStore` (`RelayCrew/App/DemoStore.swift`)
using `LogPipe` for unified demo logging. The Clean Architecture folders (`Domain/`, `Data/`, `Foundation/`) are
scaffolded for when live Relay server networking and persistence are added; keep new live business logic in those
layers rather than growing `DemoStore` once real features start.

## Verify your work (the loop)

Run these from `ios/RelayCrew` and make them pass **before** declaring a task done — do not reason about correctness,
check it.

```bash
make verify        # SwiftFormat --lint + SwiftLint --strict (read-only gate; no CI runs it, so run it yourself)
make fix           # auto-format + auto-fix lint — run this before committing
```

Build, test, or run the automated XCUITest check suite on a simulator (pick an installed device with
`xcrun simctl list devices` and pass `SIMULATOR_NAME` if needed):

```bash
scripts/run-ui-checks.sh   # launches simulator, runs RelayCrewUITests, writes timestamped report to ui-test-results/
```

Or invoke `xcodebuild` directly:

```bash
xcodebuild build -scheme RelayCrew-Dev \
  -destination 'platform=iOS Simulator,name=iPhone 16' | xcbeautify
xcodebuild test  -scheme RelayCrew-Dev \
  -destination 'platform=iOS Simulator,name=iPhone 16' | xcbeautify
```

- Unit tests use **Swift Testing** (`import Testing`, `@Test`, `#expect`); UI tests in `RelayCrewUITests/` use XCTest.
- For **UI/SwiftUI** work, a green build + a run on the simulator (`scripts/run-ui-checks.sh` or XcodeBuildMCP
  screenshots) is the verification, not a unit test alone.

## Setup

```bash
make bootstrap     # installs Mint + pinned tools (Mintfile) + pre-commit hooks
make help          # list every make target
```

## MCP servers (hands & eyes)

This folder ships [`.mcp.json`](.mcp.json) for agents opened directly inside `ios/RelayCrew/` (when working from the
monorepo root, configure these servers in your editor/client if you need them):

- **xcodebuild** ([XcodeBuildMCP](https://github.com/cameroncooke/XcodeBuildMCP)) — build, test, run on a simulator,
  and take **screenshots** to verify UI visually. Requires Node (`npx`). The `xcode-ide` tools (`RenderPreview`, live
  diagnostics, Swift REPL) require **Xcode open**.
- **sosumi** (<https://sosumi.ai>) — search/fetch **current Apple documentation**; use it instead of trusting training
  memory for SwiftUI / UIKit / Foundation APIs.

## Schemes & configuration

Three schemes, each driven by its own `.xcconfig` in `RelayCrew/Config/<Env>/` (bundle id, app name, env values change
automatically — never hardcode them):

| Scheme | Configuration |
|---|---|
| `RelayCrew-Dev` | `Debug-Dev` |
| `RelayCrew-Staging` | `Debug-Staging` |
| `RelayCrew-Prod` | `Release-Prod` |

## Conventions & guardrails (the important ones inline)

Full rules: [`docs/CONVENTIONS.md`](docs/CONVENTIONS.md). The non-negotiables:

- **No `print` / `debugPrint` / `dump` / `_printChanges`** — SwiftLint blocks these (they leak to stdout in release).
  Log via **LogPipe** (`Log.shared`, `Log.network`, `Log.ui`, or a `LogPipe.Logger`) instead.
- **No force-unwrap / implicitly-unwrapped optionals** — lint warns, and `make verify` runs `--strict`, so a stray `!`
  fails the gate.
- **`struct`/`enum` first**; mark never-subclassed classes `final`.
- **Dependency rule (for live features):** `Domain` imports nothing; `Data` and `Presentation` depend on `Domain`
  (`Presentation` also on `Foundation`); `App` wires dependencies and holds no new business logic (beyond the existing
  prototype `DemoStore`). See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).
- **Adding a file:** just create it in the right folder — the project uses Xcode **synchronized folder groups**, so new
  files are picked up automatically. **Do not hand-edit `RelayCrew.xcodeproj`** to add files.
- **Never edit `.pbxproj` / `.entitlements` / `.storyboard` / `.xib`** — they corrupt easily and belong to the Xcode UI.
  Claude Code enforces this with a `PreToolUse` hook ([`.claude/hooks/guard-protected-files.sh`](.claude/hooks/guard-protected-files.sh),
  wired in both `ios/RelayCrew/.claude/settings.json` and the repo root `.claude/settings.json`). Other agents: honor
  this rule directly. Humans editing in Xcode are unaffected.

## Where things go

Folder map: [`docs/FOLDER_STRUCTURE.md`](docs/FOLDER_STRUCTURE.md) · worked example of a full feature:
[`docs/SAMPLE_FEATURE.md`](docs/SAMPLE_FEATURE.md).

## Do not

- **Do not add a Swift Package / third-party dependency without asking.** This project prefers first-party Apple
  frameworks (URLSession over Alamofire, AsyncImage over Kingfisher, …).
- **Do not trust training memory for Apple APIs.** Verify signatures and availability against current docs (the project
  targets the latest SDK); if you have the sosumi MCP, use it.
- **Do not delete pre-existing dead code, or "improve" unrelated code**, as part of an unrelated task. Keep changes
  surgical.

## More docs

> Read these on demand — only when a task touches the relevant area, not upfront.

[`docs/TOOLING.md`](docs/TOOLING.md) (lint/format/Mint/pre-commit) ·
[`docs/CI.md`](docs/CI.md) (CI philosophy) ·
[`docs/IMAGE_HYGIENE.md`](docs/IMAGE_HYGIENE.md) ·
[`docs/DEAD_CODE.md`](docs/DEAD_CODE.md) ·
[`docs/USAGE.md`](docs/USAGE.md) ·
[`docs/CHECKLIST.md`](docs/CHECKLIST.md)
