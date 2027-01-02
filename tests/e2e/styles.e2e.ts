/** Shared styles (#463): on every page the Owner can open, in each preset, controls and text are drawn at the sizes of the token scale. */
import { expect } from 'e2e';
import { on, relay } from './support/live.ts';
import { USUAL } from './support/pages.ts';
import { onTokenScale } from './support/style-probe.ts';
import { clean, DESKTOP, goTo, look, menu, noSidewaysScroll, openPanel, PHONE, tab, test } from './support/test.ts';

const live = relay(on(...USUAL));

for (const [preset, theme] of [['relay', 'dark'], ['softpop', 'light'], ['tangerine', 'dark'], ['brutalist', 'light']] as const) {
  test(`${preset} ${theme}: every page`, async ({ browser, log }) => {
    await openPanel(browser, live);
    await look(browser, preset, theme);
    for (const name of await menu(browser)) {
      await goTo(browser, name);
      await expect(browser.locator(`#page-${name}`)).toBeVisible();
      await log.quiet();
      await onTokenScale(browser, `#${name}`);
    }
    for (const path of ['/home', '/admin/flash']) {
      await browser.goto(live.adminUrl + path);
      await log.quiet();
      await onTokenScale(browser, path);
    }
  });
}

for (const [label, size] of [['desktop', DESKTOP], ['phone', PHONE]] as const) {
  test(`helpers on a ${label}: the computers, what they can do, and every look (#637)`, async ({ browser, log }) => {
    // A helper as config.json keeps one after it has gone: offline, with what it offered and when it was here.
    live.configure({ helpers: { '0123456789abcdef': {
      name: 'FOH <Mac>', token_hash: '0'.repeat(64), os: 'macos', version: '2.0.0', created: 1.0, last_seen: 1760000000.0,
      capabilities: [{ id: 'propresenter', version: 1, ops: ['status'], label: 'ProPresenter: import songs, use its network API' }],
    } } });
    await openPanel(browser, live, { page: 'helpers', size });
    await expect(browser.locator('#helperList button').first()).toBeVisible();
    const row = browser.locator('#helperList tr').first();
    for (const said of ['FOH <Mac>', 'macOS', 'Offline', 'ProPresenter: import songs', '2025']) await expect(row).toContainText(said);
    await tab(browser, 'Install & pair');
    await browser.locator('#helperCodeBtn').click();
    await expect(browser.locator('#helperCmd')).toHaveText(/^relay-helper pair wss:\/\//); // it pins the certificate
    for (const preset of ['relay', 'softpop', 'tangerine', 'brutalist']) {
      for (const theme of ['light', 'dark']) {
        await look(browser, preset, theme);
        await onTokenScale(browser, `${preset} ${theme}`);
        await noSidewaysScroll(browser, `${preset} ${theme}`);
        // A section clips what is too wide for it, so ask each one, not only the page.
        expect.soft(await browser.evaluate(() => [...document.querySelectorAll('#page-helpers section')].every((s) => s.scrollWidth <= s.clientWidth)),
          `${preset} ${theme}: nothing runs off the side`).toBe(true);
      }
    }
    clean(log, 'the page', { requests: false });
  });
}
