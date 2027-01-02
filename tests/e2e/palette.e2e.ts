/** The palette and the tabs inside pages, and a phone's folded tabs (#1208). Its modules are switched off and on, so the Relay is its own. */
import type { Browser } from '@e2e-dev/web';
import { expect } from 'e2e';
import { on, relay } from './support/live.ts';
import { clean, held, noSidewaysScroll, openPanel, test } from './support/test.ts';

const live = relay(on('unifi', 'signage', 'signage_web'));

async function ask(browser: Browser, query: string): Promise<void> {
  await browser.keyboard.press('Control+k');
  await expect(browser.locator('#pal.on')).toHaveCount(1);
  await browser.keyboard.type(query);
}

async function found(browser: Browser, query: string): Promise<string[]> {
  await ask(browser, query);
  const hits = await browser.locator('#res a').allTextContents();
  await browser.keyboard.press('Escape');
  await expect(browser.locator('#pal.on')).toHaveCount(0);
  return hits;
}

for (const [width, height] of [[1440, 900], [390, 844]] as const) {
  test(`${width}px: a tab is found by its name, and is still open after a reload`, async ({ browser, log }) => {
    await openPanel(browser, live, { size: { width, height } });
    for (const [query, id, title] of [['UniFi console', 'unifi_console', 'UniFi console'], ['Internet', 'unifi', 'Internet'],
      ['Wi-Fi', 'unifi_wifi', "Wi-Fi and who's on"], ['Web & YouTube', 'signageweb', 'Web & YouTube']] as const) {
      await ask(browser, query);
      await browser.keyboard.press('Enter');
      const chosen = `.page:not([hidden]) [data-tab=${id}][aria-selected=true]`;
      await expect(browser.locator(chosen)).toBeAttached();
      expect(await held(browser, chosen), `${query}: opens its tab`).toBe(title);
      await browser.reload();
      await expect(browser.locator(chosen)).toBeAttached();
    }
    expect(await found(browser, 'UniFi'), "the product's name finds each of its tabs").toHaveLength(4);
    clean(log, 'the page', { requests: false });
  });
}

test('the System page and the Network tab for racks have different names', async () => {
  const page = (await (await live.owner()).get('/admin')).text;
  for (const title of ['Racks', 'Rack layout']) expect(page).toContain(`>${title}</`);
});

test('the palette finds only what this person may open', async ({ browser }) => {
  // A viewer may look at every module's page (a member never opens the panel), but not at core's settings pages.
  await openPanel(browser, live, { as: await live.user('viewer'), size: { width: 1440, height: 900 } });
  expect(await found(browser, 'UniFi')).toHaveLength(await browser.locator('#nmTabs [data-tab^=unifi]').count());
  for (const hidden of ['Credentials', 'AI models', 'Appearance']) expect.soft(await found(browser, hidden), hidden).toEqual([]);
});

test('a module that is off is not found, and is once it is on again', async ({ browser }) => {
  const owner = await live.owner();
  await owner.post('/api/admin/modules/unifi', { enabled: false });
  await openPanel(browser, live, { size: { width: 1440, height: 900 } });
  expect(await found(browser, 'UniFi')).toEqual([]);
  await owner.post('/api/admin/modules/unifi', { enabled: true });
  await browser.reload();
  await expect(browser.locator('.page:not([hidden])')).toBeVisible();
  expect(await found(browser, 'UniFi')).toHaveLength(4);
});

test("a small phone's folded tabs", async ({ browser, log }) => {
  await openPanel(browser, live, { page: 'network/unifi_console', size: { width: 320, height: 720 } });
  await expect(browser.locator('#ufHost')).toBeVisible();
  const box = (await browser.locator('#ufHost').boundingBox())!;
  expect(box.y + box.height, "the console's first field is on the first screen").toBeLessThanOrEqual(720);
  const now = browser.locator('#page-network > .tabs-now');
  await expect.poll(() => now.allTextContents()).toEqual(['Network', 'UniFi console']); // each bar is one button naming where you are
  await now.nth(1).focus();
  await browser.keyboard.press('Enter');
  expect(await browser.locator('#nmTabs [role=tab]:visible').count(), "the page's button opens all of its tabs").toBe(await browser.locator('#nmTabs [role=tab]').count());
  expect(await browser.evaluate('document.activeElement.dataset.tab'), 'on the chosen one').toBe('unifi_console');
  await browser.keyboard.press('Escape');
  await expect(browser.locator('#nmTabs')).toBeHidden();
  expect(await browser.evaluate("document.activeElement === document.querySelectorAll('#page-network > .tabs-now')[1]"), 'Escape gives the focus back').toBe(true);
  await now.nth(0).click();
  const siblings = await browser.evaluate<string[]>("JSON.parse(document.querySelector('#nav a[data-pages~=network]').dataset.tabs).map(t => t[1])");
  const bar = browser.locator('#page-network .pagetabs [role=tab]:visible');
  await expect.poll(() => bar.allTextContents()).toEqual(siblings); // the System button leads to every sibling page
  await bar.filter({ hasText: 'Rack layout' }).click();
  await expect(browser.locator('#page-racks')).toBeVisible();
  expect(await browser.evaluate('document.activeElement.textContent'), "the focus is on the new page's button").toBe('Rack layout');
  await noSidewaysScroll(browser);
  clean(log, 'the page', { requests: false });
});
