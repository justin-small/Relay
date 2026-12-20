# Relay operator studies

## Start with the current screen

Inventory the live controls, their labels, validation, permissions, confirmations and outcomes before changing layout. Keep one set of actions across Console and Grid. Prefer the shipping control scripts with a local data adapter. Call out simulated behavior and keep the rehearsal isolated from equipment.

Use the language of the task. Appearance saves a viewer design. Broadcast Overlay saves a browser source. Check the wording in guides, empty states, confirmations, assistive labels and feedback as well as headings.

## Make the current state easy to read

- Console keeps the working list beside its editor. Both columns move with the page. Avoid pinned sidebars and nested vertical scrollbars in all layouts. Grid lets operators compare items without opening them.
- Keep names, status and the most frequent action close together. Label states with words. Green marks normal operation, blue marks a temporary hold and amber marks a display that needs attention.
- Use the existing Relay type, surfaces and green accent. Keep destructive actions quieter than everyday controls and confirm destructive changes. Use tabular numbers for clocks and counts.
- Preserve the operator’s context after an action. Show which program resumed after a hold. Distinguish a saved change from a preview.
- Keep screen previews proportional. Show the assigned content separately from connectivity so an offline display cannot be mistaken for a live feed.

## Show the relationship

- **Screens** combines room or name search with All, Offline and Held. Counts describe the whole venue. Show an explicit empty result when filters intersect.
- **Schedules** uses seven local days. Each day has a capture track above a second track for other schedules. Split overnight runs at midnight. The list remains the source of exact times and linked outputs.
- **Automation** presents the trigger, any conditions, then actions in execution order. Keep the same reading order when the flow stacks on phones. Separate recent activity from the editable rule.

## Verify the result

Check desktop, tablet and phone widths, keyboard navigation and reduced motion. Prefer 44 px touch targets on phones. Test empty searches, disabled items, two-way edits, undo or release, and the handoff to the next screen. Compare the gallery thumbnails against the final rendered screens.

## Sources reviewed for this pass

[Hallmark](https://github.com/Nutlope/hallmark), [UI/UX Pro Max](https://github.com/nextlevelbuilder/ui-ux-pro-max-skill), [Taste](https://github.com/Leonxlnx/taste-skill) and [Jakub’s Skills](https://github.com/jakubkrehel/skills) informed the hierarchy and interaction review. [Diagram Design](https://github.com/cathrynlavery/diagram-design) and [Archify](https://github.com/tt-a1i/archify) informed the rule flow. [Stitch Skills](https://github.com/google-labs-code/stitch-skills) informed this local design brief.

[Scroll World](https://github.com/oso95/scroll-world), [Frontend Slides](https://github.com/zarazhangrui/frontend-slides) and [AI Website Cloner](https://github.com/JCodesMore/ai-website-cloner-template) were reviewed for motion, presentation and comparison practices. These studies use native browser controls. No external scene generation, deck, site clone or Stitch project is required.

Reference libraries included [affectUI](https://affectui.com), [HorizonX](https://horizonx.so), [Libraries](https://libraries.dev), [Bencho](https://bencho.dev), [BoardUI](https://boardui.com), [beUI](https://beui.dev), [Transitions](https://transitions.dev), [Arc UI](https://uiarc.dev), [Kobra](https://kobra.systems) and [Evil Charts](https://evilcharts.com). No third-party components were bundled.

## Full screen collection

The gallery lists 62 operator pages and 22 viewer, account and crew views. The Selected view uses layouts.js for both gallery and study defaults. Use Grid for separate task tabs and the Session health overview. Keep one working list and its editor together in Console. Groups with paired panels have at most two visible at a time. Align their top edges and keep left-side navigation and selections neutral. Reserve colored dots for actual status. Preserve the color of media previews and color inputs. The picker uses 1 for Console and 2 for Grid. Gallery URLs retain the original Grid identifier of 3 for compatibility.

The collection uses markup from a disposable Relay demo with all modules enabled. The HTML references the repository's current scripts and styles. Keep it inside this checkout. The local rehearsal blocks network requests and form submissions. Use sample values only. Timers, camera tally, chat, crew communication and selected settings use temporary in-memory state. Connected services, real credentials, external links, device access and server-side persistence are outside the simulation. Crew Intercom models the controls locally with the microphone disabled.

When refreshing the collection, check the live screen IDs against the directory. Compare the available actions in each study with the current Relay controls, including tabs, disclosure panels and empty states. Verify both layouts at 1440, 1024 and 390 pixels and refresh the gallery previews from the rendered studies. Keep the gallery and audit navigation independent.
