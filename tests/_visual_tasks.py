"""What an operator does on a Sunday, done in the browser, and then asked of the fake gear: did it get there, and does the page
say so? Run by tests/visual.py after the pictures, one after another, because each changes the church.

A task raises, or fails an `expect`, when something is not as it should be. Every wait ends as soon as the thing happens.
"""
from __future__ import annotations

import io
import re
from pathlib import Path
from typing import Any

from _church import ADMIN, OWNER, VIEWER
from _harness import await_for
from _live import PASSWORD

PANEL, WATCH = f"https://127.0.0.1:{ADMIN}", f"http://127.0.0.1:{VIEWER}"
SOON = 15.0                     # seconds: a fake that went away is asked again with a growing wait


class Hands:
    """One task's browser, and the fake gear it works on."""

    def __init__(self, studio, context):
        self.church, self.context, self.seen = studio.church, context, []
        self.watch = studio.watch

    async def open(self, address: str) -> Any:
        page = await self.context.new_page()
        self.seen.append(self.watch(page))
        await page.goto(address, wait_until="load")
        return page

    async def panel(self, name: str) -> Any:
        page = await self.open(f"{PANEL}/admin#{name}")
        await page.locator(f"#page-{name}").wait_for()
        return page

    async def fake(self, device: str, found) -> None:
        """Wait until the fake's own state says so: it changed because Relay told it to."""
        last: dict = {}

        def ok() -> bool:
            last.update(self.church.mock.devices()[device]["state"])
            return found(last)
        assert await await_for(ok, interval=0.05), f"the fake {device} never got it: {str(last)[:300]}"


async def sign_in(h: Hands) -> None:
    from playwright.async_api import expect
    page = await h.open(PANEL + "/admin")
    await page.get_by_label("Username").fill(OWNER)
    await page.get_by_label("Password").fill("not the password")
    await page.get_by_role("button", name="Sign in").click()
    await expect(page.get_by_role("alert")).to_be_visible()
    h.seen[0].clear()                           # the browser reports the refusal, which was wanted
    await page.get_by_label("Password").fill(PASSWORD)
    await page.get_by_role("button", name="Sign in").click()
    await expect(page.locator("#nav")).to_be_visible()


async def switch_the_program_camera(h: Hands) -> None:
    from playwright.async_api import expect
    page = await h.panel("blackmagic")
    await page.locator('#page-blackmagic [data-act="pgm:3"]').first.click()
    await h.fake("atem", lambda s: s["program"] == 3)
    await expect(page.locator('#page-blackmagic [data-act="pgm:3"]').first).to_have_class("hw-btn pgm")


async def change_the_obs_scene(h: Hands) -> None:
    from playwright.async_api import expect
    page = await h.panel("obs")
    scene = page.locator("#page-obs").get_by_role("button", name="Worship", exact=True)
    await scene.click()
    await h.fake("obs", lambda s: s["program"] == "Worship")
    await expect(scene).to_have_attribute("title", "On air")


async def show_the_next_slide(h: Hands) -> None:
    from playwright.async_api import expect
    page = await h.panel("ppcontrol")
    slides = page.locator("#page-ppcontrol .ppcue")
    await expect(slides.nth(0)).to_have_class("ppcue live")
    await page.locator("#pcNext").click()
    await h.fake("propresenter", lambda s: s["slide"] == 1)
    await expect(slides.nth(1)).to_have_class("ppcue live")


async def fire_a_lighting_cue(h: Hands) -> None:
    before = h.church.mock.devices()["lightkey"]["state"]
    page = await h.panel("lighting")
    await page.locator("#page-lighting .rl-press", has_text="Strobe").first.click()
    await h.fake("lightkey", lambda s: s != before)


async def mute_the_pastor(h: Hands) -> None:
    from playwright.async_api import expect
    page = await h.panel("audio_mixers")
    mutes = page.locator("#page-audio_mixers .ammute")
    await page.locator("#page-audio_mixers .ammute[data-on='0']").first.wait_for()
    pastor = await mutes.evaluate_all("all => all.findIndex(b => b.dataset.on === '0')")
    await mutes.nth(pastor).click()
    await h.fake("yamaha", lambda s: s["channel 1 on"] == "0")
    await expect(mutes.nth(pastor)).to_have_text("Muted")


async def flash_an_alert(h: Hands) -> None:
    """One phone sends it, another sees it on, and the first stops it."""
    from playwright.async_api import expect
    drums, singer = await h.open(WATCH + "/alert"), await h.open(WATCH + "/alert")
    await drums.get_by_label("Who are you?").fill("Drums")
    await drums.get_by_role("button", name="Save").click()
    sent, heard = (p.locator(".alert-btn", has_text="Speed up") for p in (drums, singer))
    await sent.click()
    await expect(heard).to_have_attribute("aria-pressed", "true")
    await expect(heard).to_contain_text("from Drums")
    # Relay takes a second tap within 0.8 s (PRESS_GAP_S) for a slip of the finger.
    await expect(sent).to_contain_text(re.compile(r"1:5[0-8] left"))
    await sent.click()
    await expect(heard).to_have_attribute("aria-pressed", "false")


async def add_a_schedule(h: Hands) -> None:
    from playwright.async_api import expect
    page = await h.panel("schedules")
    await page.locator("#schedAdd").click()
    await page.locator("#schedName").fill("Christmas Eve")
    # A schedule that starts the captions counts as in use, and Relay does not delete one of those.
    await page.locator("#schedEngine").uncheck()
    await page.locator("#schedSave").click()
    row = page.locator("#schedList tr", has_text="Christmas Eve")
    await expect(row).to_be_visible()
    await page.reload()
    await expect(row).to_be_visible()
    await row.get_by_role("button", name="Delete").click()
    await page.locator("dialog[open]").get_by_role("button").first.click()
    await expect(row).to_have_count(0)


async def lose_a_device_and_get_it_back(h: Hands) -> None:
    from playwright.async_api import expect
    page = await h.panel("obs")
    scene = page.locator("#page-obs").get_by_role("button", name="Walk-in", exact=True)
    await expect(scene).to_be_enabled()
    h.church.mock.act("obs", "offline")
    try:
        await expect(scene.and_(page.locator(":enabled"))).to_have_count(0, timeout=SOON * 1000)
    finally:
        h.church.mock.act("obs", "online")
    await expect(scene).to_be_enabled(timeout=SOON * 1000)


TASKS = [sign_in, switch_the_program_camera, change_the_obs_scene, show_the_next_slide, fire_a_lighting_cue, mute_the_pastor,
         flash_an_alert, add_a_schedule, lose_a_device_and_get_it_back]


async def do_tasks(studio, size: tuple[int, int], report: Path) -> None:
    from _shots import save
    from PIL import Image
    for task in TASKS:
        name = "task/" + task.__name__.replace("_", "-")
        if not studio.wanted(name):
            continue
        context = await studio.context(size, signed_in=task is not sign_in, still=False)
        context.set_default_timeout(5000)
        hands = Hands(studio, context)
        row = {"name": name, "address": "", "problems": [], "result": "", "state": "ok"}
        try:
            await task(hands)
        except Exception as why:  # noqa: BLE001 - one task that fails is one failure, and the rest are still tried
            row.update(state="failed", result=" ".join(str(why).split())[:600])
            if context.pages:
                save(Image.open(io.BytesIO(await context.pages[-1].screenshot())), report / "actual" / f"{name}.webp")
        row["problems"] = [p for seen in hands.seen for p in seen]
        studio.rows.append(row)
        await context.close()
