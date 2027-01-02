/** The panel's shell (#434): the same pages through each layout setting and at phone width, its menus by keyboard, and its tasks. */
import { expect } from 'e2e';
import type { Browser } from '@e2e-dev/web';
import { on, relay } from './support/live.ts';
import { USUAL } from './support/pages.ts';
import { onTokenScale } from './support/style-probe.ts';
import { clean, goTo, held, menu, navClick, noSidewaysScroll, openPanel, PHONE, tab, test, until } from './support/test.ts';

const live = relay(on(...USUAL));

const LAYOUTS = [['inset/icon', { sb: 'inset', collapse: 'icon', cl: true }], ['flat/offcanvas', { sb: 'sidebar', collapse: 'offcanvas', cl: false }],
  ['floating', { sb: 'floating', collapse: 'icon', cl: false }]] as const;
for (const [label, layout] of LAYOUTS) {
  test(`${label}: every page is shown and marked current`, async ({ browser, log }) => {
    await openPanel(browser, live);
    await browser.evaluate((l) => {
      const h = document.documentElement;
      h.dataset.sb = l.sb;
      h.dataset.collapse = l.collapse;
      return h.classList.toggle('cl', l.cl);
    }, layout);
    const names = await menu(browser);
    expect(names.length, 'the menu is there').toBeGreaterThanOrEqual(10);
    for (const name of names) {
      log.clear();
      await goTo(browser, name);
      await expect(browser.locator(`#page-${name}`)).toBeVisible();
      await log.quiet();
      expect.soft(await browser.evaluate(() => [[...document.querySelectorAll<HTMLElement>('.page:not([hidden])')].map((p) => p.dataset.page!),
        document.querySelector<HTMLElement>('#nav a[aria-current=page]')!.dataset.page!]), `#${name}: shown, and current in the menu`).toEqual([[name], name]);
      clean(log, `#${name}`, { requests: false });
    }
    await noSidewaysScroll(browser);
  });
}

test('Session health: live feeds and diagnostics', async ({ browser, log }) => {
  await openPanel(browser, live);
  await navClick(browser, 'health');
  for (const shown of ['#translationPanel', '#feedBox .empty', '#translationBox .empty']) await expect(browser.locator(shown)).toBeVisible();
  const source = await browser.locator('#feedBox').boundingBox(), translated = await browser.locator('#translationBox').boundingBox();
  expect(Math.abs(source!.y - translated!.y), 'source and translation start level').toBeLessThan(1);
  const target = await browser.locator('#feedSel').inputValue();
  await browser.locator('#feedScroll').uncheck();
  await browser.locator('#feedHistory').check();
  await browser.locator('#feedSel').selectOption({ value: '' });
  await expect(browser.locator('#feedBox')).toBeVisible();
  await expect(browser.locator('#translationPanel')).toBeHidden();
  await browser.locator('#feedSel').selectOption({ value: target });
  await expect(browser.locator('#translationBox .empty')).toBeVisible();
  await expect(browser.locator('#feedScroll')).toBeChecked();
  await browser.locator('.sound-check summary').click();
  await onTokenScale(browser, 'the audio check');
  await browser.locator('#noSound button').click();
  await expect(browser.locator('#noSound .nosound-steps')).toBeVisible();
  await expect(browser.locator('#feedBox')).toBeVisible();
  expect(log.errors).toEqual([]);
});

test('Audio tasks: tab navigation preserves unsaved settings', async ({ browser, log }) => {
  await openPanel(browser, live);
  await navClick(browser, 'audio');
  await browser.locator('#audio-source-tab').press('ArrowRight');
  await expect(browser.locator('#mtAdd')).toBeVisible();
  await browser.locator('#audio-mix-tab').click();
  await browser.locator('#mrTarget').fill('-19.5');
  await browser.locator('#audio-mix-tab').press('End');
  await expect(browser.locator('#lvSave')).toBeVisible();
  await browser.locator('#audio-log-tab').press('ArrowLeft');
  await expect(browser.locator('#mrTarget')).toHaveValue('-19.5');
  await navClick(browser, 'audiobus');
  await browser.locator('#bus-routing-tab').click();
  for (const together of ['#abAddLane', '#abAddOut', '#abSave']) await expect(browser.locator(together)).toBeVisible();
  await browser.locator('#bus-matrix-tab').click();
  await expect(browser.locator('#bus-matrix')).toBeVisible();
  await expect(browser.locator('#abSave')).toBeHidden();
  expect(log.errors).toEqual([]);
});

test('phone width: the menu is a drawer', async ({ browser }) => {
  const shut = () => until(browser, 'the drawer is shut', () => document.getElementById('aside')!.getBoundingClientRect().right <= 0);
  const open = () => until(browser, 'the drawer is open', () => document.getElementById('aside')!.getBoundingClientRect().left >= 0);
  await openPanel(browser, live, { size: PHONE });
  await shut();
  await browser.locator('#sbToggle').click();
  await open();
  await navClick(browser, 'audio');
  await shut();
  expect(await browser.evaluate('location.hash')).toBe('#audio');
  await noSidewaysScroll(browser);
  await browser.locator('#sbToggle').click();
  await open();
  await browser.keyboard.press('Escape');
  await shut();
});

test('narrow phone: the panel and its tables fit', async ({ browser }) => {
  await openPanel(browser, live, { size: { width: 320, height: 812 } });
  for (const name of ['ndi', 'security']) {
    await goTo(browser, name);
    await expect(browser.locator(`#page-${name}`)).toBeVisible();
    expect.soft(await browser.evaluate("(() => { const e = document.getElementById('inset'); return e.scrollWidth - e.clientWidth; })()"), `${name}: pixels the panel scrolls sideways`).toBeLessThanOrEqual(0);
  }
  await expect(browser.locator('#secLimits tr').first()).toBeVisible();
  expect(await browser.evaluate("(() => { const e = document.querySelector('#secLimits').closest('.tablescroll'); return e.scrollWidth - e.clientWidth; })()"),
    'long upload paths wrap inside the limits table').toBeLessThanOrEqual(0);
});

test('operator tasks: find controls and keep editors independent', async ({ browser, log }) => {
  const chosen = browser.locator('#page-users .task-tabs [aria-selected=true]');
  await openPanel(browser, live, { page: 'users' });
  await browser.locator('#page-users .page-find summary').click();
  await browser.locator('#page-users .page-find input').fill('Trusted devices');
  await browser.locator('#page-users .page-matches button').last().click();
  await expect(chosen).toHaveText('Trusted devices');
  await chosen.press('Home');
  await expect(chosen).toHaveText('People');
  const owner = browser.locator('#userList tr').filter({ hasText: '(you)' });
  await owner.click();
  await expect(browser.locator('#editUserName')).toBeVisible();

  await goTo(browser, 'modules');
  await expect(browser.locator('#moduleList button').first()).toBeVisible();
  await browser.locator('#moduleSearch').fill('talkback');
  await browser.locator('#moduleList button').filter({ hasText: 'Talkback' }).first().click();
  await expect(browser.locator('#moduleDetail .switch:has(input[type=checkbox])')).toBeVisible();

  await goTo(browser, 'appearance');
  await browser.locator('#viewer-ovPresets [data-p=slate]').click();
  await tab(browser, 'Position & size');
  await browser.locator('#viewer-ovFont').press('ArrowRight');
  const size = await browser.locator('#viewer-ovFont').inputValue();
  await browser.locator('#viewer-ovName').fill('Test display');
  await browser.locator('#viewer-ovSave').click();
  await expect(browser.locator('#viewer-ovList button').first()).toBeVisible();
  expect((await browser.locator('#page-appearance').textContent())!.toLowerCase(), 'the viewer uses display wording').not.toContain('overlay');
  await goTo(browser, 'overlay');
  await browser.locator('#ovList tr').filter({ hasText: 'Test display' }).getByRole('button', 'Edit', { exact: false }).click();
  await expect(browser.locator('#ovFont')).toHaveValue(size);

  await goTo(browser, 'blocklist');
  await browser.locator('#blocklist').fill('nino\nred light');
  await browser.locator('#blockSample').fill('Niño, red light and red lights');
  await expect.poll(() => browser.evaluate("document.querySelector('#blockPreview').textContent")).toBe(', and red lights');
  await browser.locator('#revertBlocklist').click();
  expect(await browser.locator('#blocklist').inputValue(), 'revert restores the saved terms').not.toContain('red light');
  clean(log, 'the page', { requests: false });
});

const root = (browser: Browser) => browser.evaluate(() => [document.documentElement.dataset.preset!, document.documentElement.dataset.theme!]);

test('keyboard, preferences and the palette', async ({ browser }) => {
  // Someone else's preferences: the Owner's are on the other tests' pages.
  const admin = await live.user('admin');
  await openPanel(browser, live, { as: admin });
  await navClick(browser, 'modules');
  const system = browser.locator('#nav [data-browse=System]');
  const output = browser.locator('#nav [data-browse=Output]');
  await expect(system).toHaveAttribute('aria-expanded', 'true');
  await output.click();
  await expect(browser.locator('#nav .directory > a[data-destination=health]')).toBeVisible();
  await expect(output).toHaveAttribute('aria-expanded', 'true');
  await expect(system).toHaveAttribute('aria-expanded', 'true');
  await output.click();
  await expect(output).toHaveAttribute('aria-expanded', 'false');
  await output.click();
  await expect(system).toBeVisible();
  await output.press('Escape');
  await expect(output).toHaveAttribute('aria-expanded', 'false');
  await navClick(browser, 'users');
  await expect(browser.locator('#page-users')).toBeVisible();
  await expect(browser.locator('#nav .directory-group a[data-destination=users][aria-current=page]')).toBeVisible();

  const palette = browser.locator('#pal.on');
  await browser.keyboard.press('Control+k');
  await expect(palette).toHaveCount(1);
  await browser.keyboard.type('audit');
  await expect.poll(() => browser.locator('#res a').allTextContents()).toEqual(['Audit log']);
  await browser.keyboard.press('Enter');
  await until(browser, 'Enter goes to it', () => location.hash === '#audit');
  await expect(palette).toHaveCount(0);
  await browser.keyboard.press('Control+k');
  await browser.keyboard.type('zzzz');
  await expect(browser.locator('#res .none')).toHaveText('No results found.');
  await browser.keyboard.press('Escape');
  await expect(palette).toHaveCount(0);

  await browser.locator('#lookBtn').click();
  await expect(browser.locator('.pop.pp.in')).toHaveCount(1);
  await expect(browser.locator('#lookBtn')).toHaveAttribute('aria-expanded', 'true');
  await browser.locator('.pop [data-k=ui_preset], #selP').first().click();
  await browser.locator(".pop .mi:has-text('Brutalist')").click();
  await expect.poll(async () => (await root(browser))[0]).toBe('brutalist');
  await browser.locator('.pop [data-k=ui_mode][data-v=light]').click();
  await expect.poll(() => root(browser)).toEqual(['brutalist', 'light']);
  await browser.keyboard.press('Escape');
  await expect(browser.locator('.pop')).toHaveCount(0);
  expect(await browser.evaluate('document.activeElement.id'), 'focus goes back to the button').toBe('lookBtn');
  const saved = async () => (await (await live.user('admin')).get('/api/admin/me')).text;
  await expect.poll(saved).toContain('brutalist');
  await browser.reload();
  expect(await root(browser), 'the choice survives a reload').toEqual(['brutalist', 'light']);
  await browser.locator('#lookBtn').click();
  await browser.locator('#rst').click();
  await expect.poll(saved).not.toContain('brutalist');
  await browser.reload();
  expect(await root(browser), 'Restore Defaults puts the Relay look back').toEqual(['relay', 'dark']);

  await browser.locator('#acctBtn').click();
  await expect.poll(() => browser.locator('.pop .mi').allTextContents()).toEqual(['Account', 'Sign out']);
  await browser.locator(".pop .mi:has-text('Sign out')").click();
  await expect(browser.locator('input[type=password]').first()).toBeVisible();
  expect(await held(browser, '#nav')).toBe('');
});
