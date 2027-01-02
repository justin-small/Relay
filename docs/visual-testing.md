# Visual tests

`tests/visual.py` opens every page of Relay in a browser, and compares it with a picture kept from when it was right.

It runs on a real `relay-server`, set up for a made-up church ("Grace Hill Church") and connected to `relay-mock`
([mock-server.md](mock-server.md)). The module settings are the ones `tests/test_mock_devices_live.py` proves; both take them
from `tests/_mock.py`.

## Run it

```bash
.venv/bin/pip install -r tests/visual-requirements.txt
.venv/bin/python -m playwright install chromium-headless-shell
.venv/bin/python tests/visual.py
```

| Command | |
| --- | --- |
| `tests/visual.py` | Everything. |
| `tests/visual.py -k blackmagic obs` | Only pictures whose name contains one of these. |
| `tests/visual.py --update` | Keep what the pages look like now as right. Works with `-k`. |
| `tests/visual.py serve` | Only open the church, to look round it by hand. It prints the addresses and sign-ins. |

The result is `test-results/visual/index.html`: for each page that differs, the kept picture, the new one and the changed
pixels in red. The church uses fixed ports (46100 to 46205), so only one can run on a computer at a time.

`tests/run_all.py` does not run it.

## When a page is changed on purpose

Run it, look at the report, and if every difference is one you meant, run it again with `--update` and commit the pictures with
the change. `--update` keeps a picture only when two in a row are the same. Without `-k` it also removes the pictures of pages
that no longer exist. It keeps whatever is on the page, faults included, so look before you keep.

## What is checked

- **Pages.** Every page in the Owner's menu and each of its tabs, at 1440 x 900. The pages, without the other tabs, at phone
  size. The viewer, crew, sign-in, overlay, board, signage and screen pages. The list is read from the panel's own menu, so a
  new page is found by itself and fails until its picture is kept.
- **Faults.** Script errors, console errors, failed requests, an empty page, and a page that scrolls sideways.

The same church is also worked on: `tests/e2e/church.e2e.ts` does nine jobs an operator does on a Sunday and asks the fake gear
whether each one arrived. Sign in, cut the ATEM, change the OBS scene, advance a slide, fire a lighting cue, mute a channel, send
an alert between two phones, add and delete a schedule, lose a device and get it back. Run it with `npx e2e run church` from
`tests/e2e`.

## Why the pictures come out the same

`tests/_shots.py` stops the page's timers and streams, and rewrites what cannot repeat (times, dates, fingerprints). Captions are
three fixed lines. The page is also told of a made-up computer in place of the one the test runs on: one address, one network port
and one sound card. No picture may show a real computer's name, address or devices, because the pictures are committed.

Hidden, and so not checked: meters, video, QR codes, canvases, and the rundown's clock marks (`HIDE` in `visual.py`).
Not looked at: Network's "This computer" tab, and the pages of NDI, Furman, Ableton, the RF monitor and Remote access, which
are off because they search the computer or its network.

## Pictures per system

Each system draws text its own way, so pictures are kept in `tests/visual_baselines/<macos|linux|windows>/`. Where there are none,
no pictures are compared; the faults are still checked, and the run says so.

CI runs on Linux. To record its pictures, start the Tests workflow by hand with **Record the Linux pictures** ticked, download
the `visual-report` artifact, look at the pictures in its `tests/visual_baselines/linux`, and commit that folder.

## Adding to the church

What the fakes hold is in `native/relay-server/examples/relay-mock/church.rs`; what an operator would have set up is in
`tests/_church.py`, entered through Relay's own API. Every name, address and word is invented: keep it so.
