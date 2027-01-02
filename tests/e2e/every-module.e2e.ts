/**
 * Every other module on, and each of its pages opened by the Owner and by a viewer. The modules roles.e2e.ts runs are left off
 * here: their pages are opened there, and two of them would fight over the same ports.
 */
import { existsSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { expect } from 'e2e';
import { on, relay } from './support/live.ts';
import { NAV, USUAL } from './support/pages.ts';
import { NATIVE } from './support/server.ts';
import { clean, everyPage, goTo, openPanel, test } from './support/test.ts';

const MODULES = readdirSync(join(NATIVE, 'modules')).filter((id) => existsSync(join(NATIVE, 'modules', id, 'Cargo.toml')) && !USUAL.includes(id));
const live = relay(on(...MODULES));

test('every module is on', async () => {
  expect(MODULES.length, 'the modules were listed').toBeGreaterThanOrEqual(25);
  const listed = (await (await live.owner()).get('/api/admin/modules')).json.modules as { id: string; enabled: boolean }[];
  expect(MODULES.filter((id) => !listed.find((m) => m.id === id)?.enabled), 'the modules that are not on').toEqual([]);
});

for (const role of ['owner', 'viewer'] as const) {
  test(`${role}: every module's pages open with no error`, async ({ browser, log }) => {
    await openPanel(browser, live, { as: await live.user(role) });
    const names = (await everyPage(browser)).filter((name) => !(name in NAV));
    expect(names.length, 'module pages are in the menu').toBeGreaterThan(0);
    for (const name of names) {
      log.clear();
      await goTo(browser, name);
      await expect(browser.locator(`#page-${name}`)).toBeVisible();
      await log.quiet();
      expect.soft(await browser.locator(`#page-${name}`).textContent(), `#${name}: the page says something`).toMatch(/\S/);
      clean(log, `#${name}`);
    }
  });
}
