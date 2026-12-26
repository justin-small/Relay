"""The whole interface, looked at: a made-up church on a real Relay and the fake gear (tests/_church.py), every page of it
opened in a browser, checked for errors, and compared with a picture kept from when it was right. docs/visual-testing.md.

    python tests/visual.py                    # everything: the pages, then the tasks that reach the fake gear
    python tests/visual.py -k blackmagic      # only pictures and tasks whose name contains this
    python tests/visual.py --update           # keep what the pages look like now as right (read the report first)
    python tests/visual.py serve              # just run the church, to look round it by hand

Needs `pip install -r tests/visual-requirements.txt` and `python -m playwright install chromium-headless-shell`. Pictures
are kept per operating system (tests/visual_baselines/<system>/), because each draws text its own way.
"""
from __future__ import annotations

import argparse
import asyncio
import html
import io
import re
import shutil
import sys
import urllib.parse
from functools import partial
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _church import ADMIN, JOIN, SIGNAGE, VIEWER, Church, serve  # noqa: E402
from _harness import check, done, eq, no_display, section  # noqa: E402
from _live import ROOT  # noqa: E402

SYSTEM = {"darwin": "macos", "win32": "windows"}.get(sys.platform, "linux")
BASELINES = Path(__file__).resolve().parent / "visual_baselines" / SYSTEM
REPORT = ROOT / "test-results" / "visual"
AT_ONCE = 10                   # pages open together
TRIES = 3                       # a picture taken in the middle of a redraw is taken again
TALLEST = 6000
DESKTOP, PHONE, TV = (1440, 900), (390, 844), (1280, 720)
PANEL, WATCH = f"https://127.0.0.1:{ADMIN}", f"http://127.0.0.1:{VIEWER}"
STREAMS = ("/stream", "/events", "/ws", "/api/alerts/screen")

# Parts of a page that show the computer the test runs on, or move by themselves. They are hidden, but keep their place.
HIDE = ["canvas", "video", ".qr", ".qrbox", ".urlqr", "#crQr", "#crAppQr", "[data-meter]", ".meter > *", "meter",
        ".tick", ".playhead", "#hBar"]          # the rundown screen's clock marks, its line at the present time and its progress bar

# This tab lists the network ports of the computer the test runs on.
NOT_LOOKED_AT = {("network", "This computer")}


def public_pages() -> list[tuple[str, str, tuple[int, int], bool]]:
    """Name, address, size, and whether the Owner is signed in."""
    out = [(f"viewer/{name}", WATCH + path, size, False)
           for name, path in (("chooser", "/"), ("transcription", "/transcription"), ("translation", "/translation"), ("both", "/both"),
                              ("status", "/status"), ("tally", "/tally"), ("alert", "/alert"))
           for size in (DESKTOP, PHONE)]
    out += [(f"screen/{name}", address, TV, False)
            for name, address in (("present", WATCH + "/present"), ("rundown", WATCH + "/screen?rundown=full"),
                                  ("captions", WATCH + "/screen?stream=translation"), ("tally-board", WATCH + "/tally?view=board"),
                                  ("overlay", WATCH + "/overlay/livestream-lower-third?demo=1"),
                                  ("board", WATCH + "/board/stage-left-monitor"),
                                  ("signage", f"http://127.0.0.1:{SIGNAGE}/signage/lobby-1"))]
    out += [("account/sign-in", PANEL + "/admin", size, False) for size in (DESKTOP, PHONE)]
    out += [(name, address, size, True) for size in (DESKTOP, PHONE)
            for name, address in (("account/home", PANEL + "/home"), ("panel/flash", PANEL + "/admin/flash"),
                                  ("crew/join", f"http://127.0.0.1:{JOIN}/crew-join"))]
    return out


class Studio:
    """The browser and what it has found."""

    def __init__(self, browser, church: Church, only: list[str], update: bool):
        from _shots import still_script
        self.browser, self.church, self.only, self.update = browser, church, only, update
        self.script = still_script(church.own)
        self.cookies = church.cookies(PANEL)
        self.room = asyncio.Semaphore(AT_ONCE)
        self.rows: list[dict] = []

    def wanted(self, name: str) -> bool:
        return not self.only or any(k in name for k in self.only)

    async def context(self, size: tuple[int, int], signed_in: bool, still: bool = True):
        width, height = size
        context = await self.browser.new_context(viewport={"width": width, "height": height}, ignore_https_errors=True, locale="en-US",
                                                 timezone_id="UTC", reduced_motion="reduce", has_touch=width < 800, is_mobile=width < 800,
                                                 service_workers="block")
        if still:
            await context.add_init_script(self.script)
            for path, body in self.church.logs.items():
                await context.route(re.compile(re.escape(path) + r"(\?|$)"), partial(self._answer, body))
        if signed_in:
            await context.add_cookies(self.cookies)
        return context

    @staticmethod
    async def _answer(body: dict, route) -> None:
        await route.fulfill(json=body)

    @staticmethod
    def watch(page) -> list[str]:
        """Script errors, console errors and failed requests, as they happen."""
        seen: list[str] = []
        streams = lambda url: any(s in urllib.parse.urlsplit(url).path for s in STREAMS)  # noqa: E731
        page.on("pageerror", lambda e: seen.append(f"script error: {e}"))
        page.on("console", lambda m: seen.append(f"console: {m.text}") if m.type == "error" else None)
        page.on("requestfailed", lambda r: None if streams(r.url) or "ERR_ABORTED" in (r.failure or "") else seen.append(f"failed: {r.url} ({r.failure})"))
        page.on("response", lambda r: seen.append(f"{r.status}: {r.url}") if r.status >= 400 and not r.url.endswith("/favicon.ico") else None)
        return seen

    async def quiet(self, page) -> None:
        """Until the page has loaded what it asks for. One that asks without end is looked at as it is."""
        from playwright.async_api import TimeoutError as TooLong
        try:
            for frame in page.frames:
                await frame.wait_for_function("() => window.__still?.quiet(400)", timeout=5000)
        except TooLong:
            pass

    async def picture(self, page, size: tuple[int, int], whole: bool):
        """The page held still. `whole` makes the window as tall as the page, so what is below the fold is seen too."""
        from PIL import Image
        for frame in page.frames:
            await frame.evaluate("() => { window.__still?.freeze(); window.__still?.plain(); }")
        await page.add_style_tag(content=", ".join(HIDE) + " { visibility: hidden !important; }")
        if whole:
            tall = await page.evaluate("() => Math.max(document.documentElement.scrollHeight, ...[...document.querySelectorAll('#inset, main')]"
                                       ".map(e => e.scrollHeight + e.getBoundingClientRect().top))")
            await page.set_viewport_size({"width": size[0], "height": max(size[1], min(TALLEST, round(tall)))})
        return Image.open(io.BytesIO(await page.screenshot(animations="disabled", caret="hide", scale="css")))

    async def look(self, name: str, address: str, size: tuple[int, int], signed_in: bool = True, tab: str | None = None,
                   whole: bool = True) -> None:
        """Open a page, check it, and compare its picture."""
        kind = {DESKTOP: "desktop", PHONE: "phone", TV: "tv"}[size]
        name = f"{name}.{kind}"
        if not self.wanted(name):
            return
        async with self.room:
            context = await self.context(size, signed_in)
            row = {"name": name, "address": address, "problems": [], "result": "", "state": "ok"}
            try:
                kept = None
                for attempt in range(TRIES):
                    if attempt or self.update:
                        await asyncio.to_thread(self.church.settle)
                    page = await context.new_page()
                    seen = self.watch(page)
                    await page.goto(address, wait_until="load")
                    await self.quiet(page)
                    if tab is not None:
                        await page.get_by_role("tab", name=tab, exact=True).locator("visible=true").first.click()
                        await self.quiet(page)
                    problems = list(seen)
                    if not (await page.inner_text("body")).strip() and "signage" not in name:
                        problems.append("the page is empty")
                    over = await page.evaluate("() => document.documentElement.scrollWidth - innerWidth")
                    if over > 0:
                        problems.append(f"the page scrolls sideways by {over} pixels")
                    taken = await self.picture(page, size, whole)
                    await page.close()
                    row["problems"] = problems
                    if self._judge(row, taken, kept):
                        break
                    kept = taken
            except Exception as why:  # noqa: BLE001 - one page that cannot be opened is one failure, and the rest are still looked at
                row.update(state="failed", result=f"could not be looked at: {str(why).splitlines()[0]}")
            finally:
                await context.close()
            self.rows.append(row)

    def _judge(self, row: dict, taken, before) -> bool:
        """Compare with the picture that is kept. False asks for another try."""
        from PIL import Image

        from _shots import compare, save
        path = BASELINES / f"{row['name']}.webp"
        if self.update:
            # Kept only once two in a row agree, so a picture taken mid-redraw never becomes what is right.
            moved = compare(before, taken) if before is not None else None
            if before is None or moved:
                row.update(state="failed", result=f"is never the same twice, so it was not kept: {moved.reason if moved else ''}")
                self._show(row, before, taken, moved)
                return False
            if path.exists() and not compare(Image.open(path), taken):
                row.update(state="ok", result="unchanged")
            else:
                row.update(state="kept", result="kept")
                save(taken, path)
            return True
        if not path.exists():
            row.update(state="new", result="has no picture to compare with: look at the new one, and keep it with --update")
            save(taken, REPORT / "actual" / f"{row['name']}.webp")
            return True
        expected = Image.open(path)
        found = compare(expected, taken)
        if not found:
            row.update(state="ok", result="")
            return True
        row.update(state="changed", result=found.reason)
        self._show(row, expected, taken, found)
        return False

    @staticmethod
    def _show(row: dict, expected, actual, found) -> None:
        """Put the pictures of a page that differs into the report."""
        from _shots import save
        for folder, picture in (("expected", expected), ("actual", actual), ("difference", found and found.picture)):
            if picture is not None:
                save(picture, REPORT / folder / f"{row['name']}.webp")


async def panel_pages(studio: Studio) -> list[tuple[str, str | None]]:
    """Every page the Owner's menu leads to, and each of its tabs, read from the panel itself so a new page is never missed."""
    context = await studio.context(DESKTOP, True)
    page = await context.new_page()
    await page.goto(PANEL + "/admin", wait_until="load")
    names = await page.eval_on_selector_all("nav a[data-page]", "as => [...new Set(as.flatMap(a => (a.dataset.pages || a.dataset.page).split(' ')))]")

    async def tabs_of(some: list[str]) -> list[tuple[str, str | None]]:
        page = await context.new_page()
        await page.goto(PANEL + "/admin", wait_until="load")
        out: list[tuple[str, str | None]] = []
        for name in some:
            await page.evaluate("n => { location.hash = n; }", name)
            await page.locator(f"#page-{name}").wait_for(state="visible")
            await studio.quiet(page)
            tabs = await page.eval_on_selector_all(f"#page-{name} [role=tablist] [role=tab]", "ts => ts.filter(t => t.getClientRects().length "
                                                   "&& !t.closest('.pagetabs') && t.getAttribute('aria-selected') !== 'true').map(t => t.innerText.trim())")
            # The tab already chosen is the page as it opens, and .pagetabs lead to other pages.
            out += [(name, None)] + [(name, t) for t in tabs if t and (name, t) not in NOT_LOOKED_AT]
        return out

    found = await asyncio.gather(*(tabs_of(sorted(names)[n::AT_ONCE]) for n in range(AT_ONCE)))
    await context.close()
    return sorted((p for some in found for p in some), key=lambda p: (p[0], p[1] or ""))


def slug(text: str) -> str:
    return re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")


async def look_at_everything(studio: Studio) -> None:
    pages = await panel_pages(studio)
    check("the panel's pages were found", len(pages) > 60, len(pages))
    jobs = [studio.look(f"panel/{name}" + (f"--{slug(tab)}" if tab else ""), f"{PANEL}/admin#{name}", DESKTOP, tab=tab) for name, tab in pages]
    jobs += [studio.look(f"panel/{name}", f"{PANEL}/admin#{name}", PHONE) for name, tab in pages if tab is None]
    jobs += [studio.look(name, address, size, signed_in, whole=size != TV) for name, address, size, signed_in in public_pages()]
    await asyncio.gather(*jobs)


def report(rows: list[dict]) -> Path:
    """One HTML page: what changed first, each with the kept picture, the new one and the difference."""
    order = {"failed": 0, "changed": 1, "new": 2, "kept": 3, "ok": 4}
    rows = sorted(rows, key=lambda r: (order[r["state"]] if not r["problems"] else 0, r["name"]))
    parts = []
    for r in rows:
        pictures = "".join(f'<figure><figcaption>{folder}</figcaption><a href="{folder}/{html.escape(r["name"])}.webp"><img loading="lazy" src="{folder}/{html.escape(r["name"])}.webp" alt=""></a></figure>'
                           for folder in ("expected", "actual", "difference") if (REPORT / folder / f"{r['name']}.webp").exists())
        problems = "".join(f"<li>{html.escape(p)}</li>" for p in r["problems"])
        if problems or r["state"] in ("failed", "changed", "new"):
            parts.append(f'<section><h2>{html.escape(r["name"])}</h2><p>{html.escape(r["result"])}</p><ul>{problems}</ul><div>{pictures}</div></section>')
    good = sum(r["state"] in ("ok", "kept") and not r["problems"] for r in rows)
    REPORT.mkdir(parents=True, exist_ok=True)
    path = REPORT / "index.html"
    path.write_text(f"""<!doctype html><html lang="en"><meta charset="utf-8"><title>Relay visual tests</title>
<style>body{{font:15px/1.5 system-ui;margin:2rem}}section{{border-top:1px solid #bbb;padding:1rem 0}}h2{{font-size:1.1rem;margin:0}}
div{{display:flex;gap:1rem}}figure{{flex:1;min-width:0;margin:0}}img{{width:100%;border:1px solid #bbb}}</style>
<h1>Relay visual tests</h1><p>{len(rows)} pictures on {SYSTEM}: {good} as they should be, {len(parts)} to look at.</p>{''.join(parts)}</html>""", encoding="utf-8")
    return path


async def run(args, church: Church) -> list[dict]:
    from playwright.async_api import async_playwright

    from _visual_tasks import do_tasks
    async with async_playwright() as pw:
        browser = await pw.chromium.launch(env=no_display())
        studio = Studio(browser, church, args.k, args.update)
        if not args.k or not all(k.startswith("task") for k in args.k):
            await look_at_everything(studio)
        await do_tasks(studio, DESKTOP, REPORT)     # last: these change what the pages show
        await browser.close()
    return studio.rows


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("action", nargs="?", choices=("test", "serve"), default="test")
    parser.add_argument("-k", nargs="*", default=[], help="only pictures and tasks whose name contains one of these")
    parser.add_argument("--update", action="store_true", help="keep the pictures as they are now")
    args = parser.parse_args()
    if args.action == "serve":
        serve()
        return
    shutil.rmtree(REPORT, ignore_errors=True)
    recorded = BASELINES.is_dir() and any(BASELINES.rglob("*.webp"))
    with Church() as church:
        rows = asyncio.run(run(args, church))
    with section("pictures"):
        for r in sorted(rows, key=lambda r: r["name"]):
            eq(f"{r['name']}: opens with nothing wrong", r["problems"], [])
            if r["name"].startswith("task/"):
                check(f"{r['name']}: works", r["state"] == "ok", r["result"])
            elif r["state"] == "new" and not recorded:
                continue
            else:
                check(f"{r['name']}: looks as it should", r["state"] in ("ok", "kept"), r["result"])
        if args.update and not args.k:
            wanted = {r["name"] for r in rows}
            for old in [p for p in BASELINES.rglob("*.webp") if p.relative_to(BASELINES).with_suffix("").as_posix() not in wanted]:
                print(f"  removed {old.name}: there is no such page now")
                old.unlink()
    if rows and not recorded and not args.update:
        print(f"\nNo pictures are kept for {SYSTEM}, so none were compared: the pages and tasks were only checked for errors. "
              "Look at test-results/visual, then run with --update to keep them.")
    print(f"\nReport: {report(rows)}")
    done()


if __name__ == "__main__":
    main()
