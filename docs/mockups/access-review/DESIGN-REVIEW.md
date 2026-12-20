# Relay mockup review

[Gallery](index.html) · [Navigation preview](sidebar.html) · [Session health](demo.html?page=health) · [Automation](demo.html?page=automation)

The review covers 62 operator screens and 22 viewer, account and crew views. Each has a Console and Grid version. Selected keeps 48 Grid and 36 Console defaults. The examples use sample data. Live equipment and server persistence are outside this review.

## What changed

| Finding | Change | Where to check |
| --- | --- | --- |
| The layout picker reserved 74 pixels below the workspace. | Put the picker beside the original-screen and gallery links. The page now uses the available height. | [Screens](demo.html?page=screens), [Network](demo.html?page=network) |
| Three equally prominent cards pushed the live text down. | Read the signal path across one row from input and waveform to dropped audio, retries and viewers. Keep the audio test, module controls and sharing next to the relevant readings. | [Session health](demo.html?page=health) |
| Search could miss a tab whose title matched the query. | Search task names as well as controls. Enter opens the matching task and moves keyboard focus there. | [Audio input](demo.html?page=audio), search for “Stream mix” |
| A phone showed three rows of category filters. | Use one selector on narrow displays. Keep the category selected when the viewport changes. | [Gallery](index.html#collection) |
| Subdued viewer text had insufficient contrast on dark backgrounds. | Increase secondary text contrast on the dark viewer. Keep the light theme’s own text colors. Improve field edges, focus and reduced-motion handling throughout the mockups. | [Translation](demo.html?page=_translation), [Sign in](demo.html?page=_login) |
| Decorative labels competed with the screen names. | Put page names first in the gallery. Keep the group and layout below them. Use sentence case and a neutral selected state in navigation. | [Navigation preview](sidebar.html) |

## Copy decisions

| Before | After | Reason |
| --- | --- | --- |
| Make live work easier to reach. | Relay screen review | Identify the document. |
| Choose a module to inspect its connection. | Removed | The module list and connection details already explain the interaction. |
| Local rehearsal · Sample values only | Simulation | Keep the rehearsal state in the header. Keep the sample-data warning in the gallery and sign-in. |
| Current screen ↗ | Original | Distinguish the original from the active study. |
| Switch it off on the Modules page | Manage module | The link opens module settings. It does not immediately disable anything. |
| Pick a view. Nothing to install — the page updates itself. | Captions update automatically. | Keep the behavior a viewer cannot infer from the choices. |
| Live English of what is being said | Live English captions | Name the output. |
| « Previous item / Next item » | Previous item / Next item | Keep slide and playlist actions distinct. Retain shortcut hints. |

Keep status dots that report actual state, warnings about live restarts, billing and credential handling, and the colors of device artwork, video previews and color inputs. The audio waveform illustrates a simulated input. Use live readings in production.

## Review methods

[Impeccable](https://github.com/pbakaus/impeccable) informed the interaction and contrast checks. [Hallmark](https://github.com/Nutlope/hallmark) supplied the rendered and static lint checks. [Unslop UI](https://github.com/felipebasurto/unslop-ui) guided the label review. [Antialgorithm](https://github.com/mankidev/antialgorithm) guided the choice to organize Session health around the signal path.

The browser sweep opens each layout at 1440, 1024 and 390 pixels. It checks loading, console errors, horizontal overflow and nested scroll regions. Additional checks cover gallery links, sidebar reachability, task switching, guide steps, cross-tab edits and synchronized scrolling. These checks do not exercise every device action.

## Verification results

All 504 screen, layout and viewport combinations completed the browser sweep. All 168 gallery previews were refreshed. The 120 JavaScript tests and the UI and style contracts passed. The sidebar exposes all 84 destinations. At 1280 pixels, the show controls now fit one header row.

Hallmark captured 125 additional screenshots of the underlying HTML files. Its final run reported 377 failures, 659 design prompts and 96 warnings. Of the failures, 173 are in shared application styles outside this mockup review, 179 concern literal colors in the mockup styles, and 25 concern other conventions including sticky controls, preview backgrounds, headings and copy. The final render scan no longer flagged field boundaries or text contrast. The earlier comparable render scan reported 545 failures. Counts refer to lint findings, not broken pages.

Impeccable still reports the viewer stylesheet’s original gray in static analysis. In Chrome the mockup override resolves to RGB (181, 181, 191) on the dark viewer. The light viewer retains its separate theme. The static detector also reports repeated alert severity stripes, gradients and a compact firmware control. Review those in the production components before carrying these changes into the application.

The remaining design work is to consolidate the individual preview, schedule, device and status colors, and verify the sticky control bars with live ProPresenter and user data. Keep branded names, empty-value placeholders, actual status lamps and transparent-output previews accurate.
