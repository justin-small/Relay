/** The pages anyone may open, with no account. */
import { expect } from 'e2e';
import { relay } from './support/live.ts';
import { clean, noSidewaysScroll, PHONE, test } from './support/test.ts';

const PUBLIC = ['/', '/transcription', '/translation', '/both', '/present', '/status'];
const live = relay();

for (const path of PUBLIC) {
  test(`${path} opens`, async ({ browser, log }) => {
    await browser.goto(live.viewerUrl + path);
    await log.quiet();
    clean(log, path);
  });

  test(`${path} fits a phone`, async ({ browser, log }) => {
    await browser.setViewport(PHONE);
    await browser.goto(live.viewerUrl + path);
    await log.quiet();
    if (await browser.locator('[data-font=up]').count() > 0) {
      expect.soft(await browser.evaluate(() => ['up', 'down'].every((k) => {
        const r = document.querySelector(`[data-font=${k}]`)!.getBoundingClientRect();
        return r.left >= 0 && r.right <= innerWidth;
      })), 'A+ and A- stay on the screen').toBe(true);
    }
    await noSidewaysScroll(browser, path);
  });
}
