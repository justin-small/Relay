/**
 * One person of each role signs in through the sign-in form. For each, the operator panel shows exactly the pages that role's
 * permissions allow (as /api/admin/me lists them), the Start button only where it may start captions, and every page the role can
 * open runs with no fault: a 403 there means the page asked for something its user may not have. A Member is sent home instead.
 */
import { expect } from 'e2e';
import { on, PASSWORD, relay, type Role } from './support/live.ts';
import { NAV, USUAL } from './support/pages.ts';
import { clean, everyPage, navClick, signIn, test, until } from './support/test.ts';

const ROLES: Role[] = ['member', 'viewer', 'operator', 'admin', 'owner'];
const live = relay(on(...USUAL));

for (const role of ROLES) {
  test(`${role}: signs in and sees what the role allows`, async ({ browser, log }) => {
    const allowed: string[] = (await (await live.user(role)).get('/api/admin/me')).json.permissions;
    await browser.goto(`${live.adminUrl}/admin`);
    await expect(browser.locator('input[type=password]')).toBeVisible();
    await signIn(browser, role, PASSWORD);

    if (!allowed.includes('admin.open')) {
      await browser.waitForURL(/\/home\/?$/);
      await log.quiet();
      expect.soft(log.errors, 'no script error while signing in').toEqual([]);
      log.clear();
      await browser.goto(`${live.adminUrl}/admin`);
      await browser.waitForURL(/\/home\/?$/);
      await log.quiet();
      clean(log, '/home');
      await expect(browser.locator('a[data-page]')).toHaveCount(0);
      return;
    }

    await expect(browser.locator('#nav')).toBeVisible();
    await log.quiet();
    expect.soft(log.errors, 'no script error while signing in').toEqual([]);
    await browser.goto(`${live.adminUrl}/admin`);
    log.clear(); // leaving the first page cuts off what it was still asking for
    await browser.reload();
    await log.quiet();
    clean(log, '/admin');
    expect.soft(await browser.evaluate<string[]>('window.RELAY_ME.permissions.slice().sort()'), "the page knows the role's permissions").toEqual([...allowed].sort());
    // Module templates share a document. Duplicate IDs can bind another page's buttons and labels.
    expect.soft(await browser.evaluate(() => [...document.querySelectorAll('[id]')].map((e) => e.id).filter((id, i, ids) => ids.indexOf(id) !== i)), 'panel element IDs are unique').toEqual([]);
    const shown = await everyPage(browser);
    const directory = await browser.evaluate(() => [...document.querySelectorAll<HTMLElement>('#nav [data-destination]')].map((a) => a.dataset.destination!));
    expect.soft([...new Set(directory)].sort(), 'the directory matches the permitted menu, tabs included').toEqual(shown);
    expect.soft(shown.filter((name) => name in NAV), 'exactly the pages the role may open are in the menu')
      .toEqual(Object.keys(NAV).filter((name) => allowed.includes(NAV[name]!)).sort());
    expect.soft(await browser.locator('#startBtn').count() > 0, 'the Start button only for those who may start captions').toBe(allowed.includes('session.control'));

    for (const name of shown) {
      log.clear();
      await navClick(browser, name);
      await log.quiet();
      clean(log, `#${name}`);
    }
  });
}

test('the panel says when it has lost Relay, and tries its first load again', async ({ browser }) => {
  await (await live.owner()).lend(browser);
  let asked = 0;
  await browser.route('**/api/admin/state', (route) => (asked++ ? route.continue() : route.abort()));
  await browser.route('**/api/admin/status/stream', (route) => route.fulfill({ status: 503, body: '' }));
  await browser.goto(`${live.adminUrl}/admin`);
  await until(browser, 'it says it is not connected', () => document.getElementById('pillTxt')!.textContent === 'NOT CONNECTED');
  await until(browser, 'the first load is tried again', () => (document.getElementById('font') as HTMLInputElement).value !== '');
  expect(asked, 'the first load failed once and was tried again').toBeGreaterThan(1);
});
