/** Signage, the phone tables and Command Center (#1204, #1207, #1210). */
import type { Browser } from '@e2e-dev/web';
import { beforeAll, expect } from 'e2e';
import { on, PASSWORD, relay, type Client, type Json } from './support/live.ts';
import { clean, goTo, noSidewaysScroll, openPanel, test, touch, type Size } from './support/test.ts';

const FIVE = [1, 2, 3, 4, 5];
const SAVED = FIVE.map((i) => ({
  id: `link${i}`, name: `Lobby welcome page ${i}`, kind: 'web',
  url: `http://192.0.2.10:8080/signage/lobby/welcome-and-notices/page?building=main&screen=${i}`,
  check: { state: 'blocked', note: 'The site could not be reached from this computer. Check the address, then check it again.' },
}));
const PHONES = FIVE.map((i) => ({ id: i, user: `Volunteer ${i}`, name: 'iPhone', signed_in: '2026-12-01T10:00:00Z',
  last_seen: '2026-12-20T10:00:00Z', renews_at: '2027-12-20T10:00:00Z', status: 'active' }));

const live = relay({ ...on('signage', 'signage_web', 'intercom', 'mcp'), signage_web: { links: SAVED } });
let loop: Json;
beforeAll(async () => {
  const owner = await live.owner();
  loop = await owner.post('/api/admin/signage/playlists', { name: 'Lobby loop' });
  for (const i of FIVE) {
    await owner.post('/api/admin/signage/screens', { name: `Lobby TV ${i}`, slug: `lobby-${i}` });
    await owner.post('/api/admin/users', { username: `volunteer${i}`, name: `Volunteer ${i}`, role: 'operator', password: PASSWORD });
  }
});

const screens = async (): Promise<Json[]> => (await (await live.owner()).get('/api/admin/signage')).json.screens;
const tv = async (slug: string): Promise<Json> => (await screens()).find((s) => s.slug === slug);

async function panel(browser: Browser, page: string, size: Size, as?: Client): Promise<void> {
  await browser.emulateMedia({ reducedMotion: 'reduce' });
  await browser.route('**/api/admin/intercom/phones', (route) => route.fulfill({ json: { phones: PHONES } }));
  await openPanel(browser, live, { page, size, as });
}

/** Whether a record's name and its button are wholly inside the window's width, with nothing round them that scrolls sideways. */
const inView = (browser: Browser, rows: string, name: string, action: string) => browser.evaluate((a) => {
  const called = (e: Element) => e.getAttribute('aria-label') ?? e.textContent!.trim();
  const row = [...document.querySelectorAll(a.rows)].find((r) => r.textContent!.includes(a.name))!;
  const title = [...row.querySelectorAll('*')].find((e) => e.textContent!.trim() === a.name && ![...e.children].some((c) => c.textContent!.trim() === a.name));
  const button = [...row.querySelectorAll('button')].find((b) => called(b) === a.action);
  return [title, button].every((e) => {
    if (!e) return false;
    const r = e.getBoundingClientRect();
    if (r.left < 0 || r.right > innerWidth || !r.width) return false;
    for (let p: Element | null = e; p; p = p.parentElement) {
      if (p.clientWidth && p.scrollWidth > p.clientWidth + 1 && getComputedStyle(p).display !== 'inline') return false;
    }
    return true;
  });
}, { rows, name, action });

for (const width of [320, 390]) {
  test(`records on a ${width}px phone: the name stays with its action, by touch and by keyboard (#1204)`, async ({ browser, log, screen }) => {
    await log.touchScreen();
    await panel(browser, 'signage', { width, height: 844 });
    for (const [page, rows, called, action] of [
      ['signage', '#sgScreens tr', 'Lobby TV', 'Edit Lobby TV'],
      ['signage/signageweb', '#swList .lrow', 'Lobby welcome page', 'Check again: Lobby welcome page'],
      ['users', '#userList tr', 'Volunteer', 'Edit Volunteer'],
      ['intercom-phones', '#icPhones tr', 'Volunteer', 'Sign out iPhone of Volunteer']] as const) {
      await goTo(browser, page);
      for (const i of FIVE) {
        await expect(browser.locator(rows).filter({ hasText: `${called} ${i}` }).getByRole('button', `${action} ${i}`)).toBeVisible();
        expect.soft(await inView(browser, rows, `${called} ${i}`, `${action} ${i}`), `${page} ${i}: name and action are both in view`).toBe(true);
      }
    }
    await goTo(browser, 'signage/signageweb');
    await expect(browser.locator('#swList .lrow').first()).toBeVisible();
    expect.soft(await browser.evaluate((said) => {
      const row = [...document.querySelectorAll('#swList .lrow')].find((r) => r.textContent!.includes('Lobby welcome page 3'))!;
      return said.filter((text) => {
        const e = [...row.querySelectorAll('*')].find((x) => x.textContent!.includes(text) && ![...x.children].some((c) => c.textContent!.includes(text)));
        return !e || e.scrollWidth > e.clientWidth || e.getBoundingClientRect().right > innerWidth || getComputedStyle(e).textOverflow === 'ellipsis';
      });
    }, ['screen=3', 'The site could not be reached']), 'what a saved link cuts off').toEqual([]);

    await goTo(browser, 'signage');
    const slug = browser.locator('#sgScreenSlug');
    await touch(log, screen.getByRole('button', 'Edit Lobby TV 4'));
    await expect(slug).toHaveValue('lobby-4');
    await browser.locator('#sgScreenCancel').click();
    await screen.getByRole('button', 'Delete Lobby TV 2').focus();
    const here = () => browser.evaluate(() => document.activeElement!.getAttribute('aria-label') || document.activeElement!.textContent!);
    const stops: string[] = [];
    while (stops.length < 6 && stops.at(-1) !== 'Edit Lobby TV 3') {
      await browser.keyboard.press('Tab');
      stops.push(await here());
    }
    // In the order they are seen: the addresses under screen 2 (one per network), then screen 3's own buttons.
    expect(stops.filter((s) => !s.endsWith('/lobby-2')), 'Tab goes down the cards as they are drawn').toEqual(['Preview Lobby TV 3', 'Edit Lobby TV 3']);
    await browser.evaluate(() => {
      document.querySelector<HTMLElement>('#sgScreens tr')!.dataset.old = '1';
      return document.dispatchEvent(new Event('relay:config'));
    });
    await expect(browser.locator('#sgScreens tr').first()).toBeVisible();
    await expect(browser.locator('#sgScreens tr[data-old]')).toHaveCount(0);
    expect(await here(), 'the list drawn again keeps the place').toBe('Edit Lobby TV 3');
    await browser.keyboard.press('Enter');
    await expect(slug).toHaveValue('lobby-3');
    await browser.locator('#sgScreenName').fill(`Lobby TV 3 at ${width}`);
    await browser.locator('#sgScreenName').press('Enter');
    await expect(browser.locator('#sgScreenForm')).toBeHidden();
    expect((await screens()).map((s) => s.name).sort(), 'only that screen changed')
      .toEqual(['Lobby TV 1', 'Lobby TV 2', `Lobby TV 3 at ${width}`, 'Lobby TV 4', 'Lobby TV 5']);
    await (await live.owner()).put(`/api/admin/signage/screens/${(await tv('lobby-3')).id}`, { name: 'Lobby TV 3', slug: 'lobby-3' });
    await goTo(browser, 'users');
    await touch(log, screen.getByRole('button', 'Edit Volunteer 4'));
    await expect(browser.locator('#editUserName')).toHaveValue('Volunteer 4');
    clean(log, 'the page', { requests: false });
  });
}

for (const width of [768, 1440]) {
  test(`records at ${width}px are still tables to compare (#1204)`, async ({ browser }) => {
    await panel(browser, 'signage', { width, height: 900 });
    for (const [page, body] of [['signage', '#sgScreens'], ['users', '#userList'], ['intercom-phones', '#icPhones']] as const) {
      await goTo(browser, page);
      await expect(browser.locator(`${body} tr`).first()).toBeVisible();
      const drawn = await browser.evaluate((s) => {
        const b = document.querySelector<HTMLTableSectionElement>(s)!, t = b.closest('table')!, box = b.closest('.tablescroll') ?? b.closest('section')!;
        return { as: [t, t.tHead!, b.rows[0]!, b.rows[0]!.cells[0]!].map((e) => getComputedStyle(e).display), fits: box.scrollWidth <= box.clientWidth };
      }, body);
      expect.soft(drawn, page).toEqual({ as: ['table', 'table-header-group', 'table-row', 'table-cell'], fits: true });
    }
  });
}

for (const [width, height] of [[320, 720], [390, 844], [1440, 900]] as const) {
  test(`a screen saved without a name says so beside the field at ${width}x${height} (#1207)`, async ({ browser, log, screen }) => {
    await panel(browser, 'signage', { width, height });
    const name = browser.locator('#sgScreenName'), said = browser.locator('#sgScreenName-error');
    await screen.getByRole('button', 'Edit Lobby TV 5').click();
    await browser.locator('#sgScreenPlaylist').selectOption({ label: 'Lobby loop' });
    await browser.locator('#sgScreenRotation').selectOption({ value: '90' });
    await name.fill('');
    await browser.locator('#sgScreenSave').click();
    await expect(said).toBeVisible();
    await expect(said).toHaveAttribute('role', 'alert');
    await expect(name).toHaveAttribute('aria-invalid', 'true');
    await expect(name).toHaveAttribute('aria-describedby', 'sgScreenName-error');
    expect(await browser.evaluate('document.activeElement.id'), 'the field has the focus').toBe('sgScreenName');
    expect(await browser.evaluate(() => ['sgScreenName', 'sgScreenName-error'].every((id) => {
      const e = document.getElementById(id)!, r = e.getBoundingClientRect();
      return r.top >= 0 && r.bottom <= innerHeight && e.contains(document.elementFromPoint(r.left + 5, (r.top + r.bottom) / 2));
    })), 'the field and the message are on the screen, clear of the top bar').toBe(true);
    expect(await browser.evaluate("document.querySelector('#sgScreenPlaylist').selectedOptions[0].textContent.trim()"), 'the rest of the draft is kept').toBe('Lobby loop');
    await expect(browser.locator('#sgScreenRotation')).toHaveValue('90');
    await expect(browser.locator('#sgScreenSlug')).toHaveValue('lobby-5');
    await browser.keyboard.type('Lobby TV 5');
    await expect(said).toHaveCount(0);
    expect(await browser.evaluate("['aria-invalid', 'aria-describedby'].map(a => document.getElementById('sgScreenName').getAttribute(a))"), 'typing clears the message').toEqual([null, null]);
    await browser.keyboard.press('Enter');
    await expect(browser.locator('#sgScreenForm')).toBeHidden();
    const saved = await tv('lobby-5');
    expect(saved, 'the corrected screen is saved with the draft').toMatchObject({ name: 'Lobby TV 5', playlist_id: loop.id, rotation: 90 });
    expect(await screens()).toHaveLength(5);
    await (await live.owner()).put(`/api/admin/signage/screens/${saved.id}`, { name: 'Lobby TV 5', slug: 'lobby-5', playlist_id: null, rotation: 0 });
    expect(log.errors).toEqual([]);
  });
}

test('the help under a child page names its own module (#1210)', async ({ browser, screen }) => {
  await panel(browser, 'signage/signageweb', { width: 390, height: 844 });
  await expect(browser.locator('#swList .lrow').first()).toBeVisible();
  const links = browser.locator('#page-signage a:visible');
  expect(await links.filter({ hasText: 'Modules page' }).allTextContents(), 'each way to switch a module off says which')
    .toEqual(['Switch Web & YouTube off on the Modules page', 'Switch it off on the Modules page']);
  expect(await links.filter({ hasText: 'etup guide' }).allTextContents(), 'each guide is named').toEqual(['Web & YouTube setup guide', 'Setup guide']);
  expect(await browser.evaluate(() => [...document.querySelectorAll<HTMLAnchorElement>('#page-signage a')]
    .filter((a) => a.getClientRects().length && a.textContent!.includes('etup guide')).map((a) => a.hash)), 'and leads to its own part of the readme')
    .toEqual(['#signage-web-pages-and-youtube', '#signage']);
  await screen.getByRole('link', 'Switch Web & YouTube off on the Modules page').click();
  await expect(browser.locator('#page-modules')).toBeVisible();
});

for (const width of [320, 390, 1440]) {
  for (const role of ['owner', 'admin'] as const) {
    test(`Command Center at ${width}px: what it says to the ${role} without a key and with one (#1210)`, async ({ browser, log }) => {
      const owner = await live.owner();
      await owner.post('/api/admin/automation/rehearsal', { on: true });
      await panel(browser, 'commandcenter', { width, height: 844 }, await live.user(role));
      await expect(browser.locator('#ccModel')).toContainText('needs a Vercel AI Gateway key');
      await expect(browser.locator('#ccSay:visible, #ccSend:visible, #ccNew:visible, #ccForget:visible')).toHaveCount(0); // nothing to type in or send
      await expect(browser.locator('#ccModel a')).toHaveCount(role === 'owner' ? 1 : 0); // a link only where it can be used
      expect(await browser.evaluate("document.getElementById('ccRehearsal').getBoundingClientRect().top >= document.querySelector('#page-commandcenter h2').getBoundingClientRect().bottom"),
        'the rehearsal line is under the heading, not beside it').toBe(true);
      expect(await browser.evaluate(() => [...document.querySelectorAll('#page-commandcenter *')]
        .filter((e) => e.getClientRects().length && !e.children.length && e.textContent!.trim() === 'Chat').length), 'Chat is said once').toBe(1);
      await noSidewaysScroll(browser);
      if (role === 'owner') {
        await browser.locator('#ccModel a').click();
        await expect(browser.locator('#page-credentials')).toBeVisible();
        const ready = (await owner.get('/api/admin/mcp')).json;
        ready.ai.ready = true; // the server's own answer, but for a key this test must not have
        await browser.route('**/api/admin/mcp', (route) => route.fulfill({ json: ready }));
        await browser.back();
        for (const shown of ['#ccSend', '#ccSay', '#ccNew']) await expect(browser.locator(shown)).toBeVisible();
        await expect(browser.locator('#ccModel a')).toHaveCount(0);
      }
      clean(log, 'the page', { requests: false });
    });
  }
}
