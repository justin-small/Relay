/** What every test here starts from: e2e's own `test`, with the page's faults and a few things done on most pages. */
import { randomUUID } from 'node:crypto';
import { test as base, type Browser } from '@e2e-dev/web';
import { expect, type Locator } from 'e2e';
import type { Client, Live } from './live.ts';
import { PageLog } from './page-log.ts';

export interface Size { width: number; height: number }
export const DESKTOP: Size = { width: 1280, height: 800 }, PHONE: Size = { width: 375, height: 812 };

export const test = base.extend<{ log: PageLog }>({
  /** What the test's pages did wrong. A test that must see none of it ends with `clean(log)`. */
  log: async ({ browser }, use) => {
    const mark: string = randomUUID();
    await browser.goto('about:blank');
    await browser.evaluate((title) => (document.title = title), mark);
    const log = await PageLog.of(mark);
    await use(log);
    log.close();
  },
});

/** No script error, no console error, and (unless the test makes requests fail) no failed request. */
export function clean(log: PageLog, where = 'the page', { requests = true } = {}): void {
  expect.soft({ errors: log.errors, console: log.console, failed: requests ? log.failed : [] }, `${where}: nothing went wrong`)
    .toEqual({ errors: [], console: [], failed: [] });
}

/** Wait until something is true of the page. */
export async function until(browser: Browser, what: string, found: string | (() => boolean)): Promise<void> {
  await expect.poll(() => browser.evaluate(found), { message: what, intervals: [50, 100, 250] }).toBe(true);
}

export async function goTo(browser: Browser, page: string): Promise<void> {
  await browser.evaluate((name) => (location.hash = name), page);
}

/** Choose one of the tabs inside a page. */
export async function tab(browser: Browser, name: string): Promise<void> {
  await browser.locator(`role=tab[name="${name}"]`).click();
}

/** Text as the document holds it, shown or not. e2e's `textContent()` is only what is drawn. */
export function held(browser: Browser, selector: string): Promise<string> {
  return browser.evaluate((s) => document.querySelector(s)?.textContent?.trim() ?? '', selector);
}

export async function noSidewaysScroll(browser: Browser, where = 'the page'): Promise<void> {
  expect.soft(await browser.evaluate(() => document.documentElement.scrollWidth - innerWidth), `${where}: pixels it scrolls sideways`).toBeLessThanOrEqual(0);
}

export async function look(browser: Browser, preset: string, theme: string): Promise<void> {
  await browser.evaluate((l) => Object.assign(document.documentElement.dataset, l) && null, { preset, theme });
}

/** The pages the menu leads to, without the other tabs of each. */
export function menu(browser: Browser): Promise<string[]> {
  return browser.evaluate(() => [...document.querySelectorAll<HTMLElement>('nav a[data-page]')].map((a) => a.dataset.page!));
}

/** Every page the menu leads to, those that are tabs of another included. */
export async function everyPage(browser: Browser): Promise<string[]> {
  const pages = await browser.evaluate(() => [...document.querySelectorAll<HTMLElement>('nav a[data-page]')]
    .flatMap((a) => (a.dataset.pages || a.dataset.page!).split(' ')));
  return [...new Set(pages)].sort();
}

/** Open a page of the panel from the operator directory, including pages that also have a tab bar. */
export async function navClick(browser: Browser, name: string): Promise<void> {
  const target = browser.locator(`#nav .directory a[data-destination='${name}']:visible`);
  if (await target.count() === 0) {
    const back = browser.locator('#nav .directory-group:not([hidden]) > button');
    if (await back.count() > 0) await back.click();
  }
  if (await target.count() === 0) {
    const title = await browser.evaluate((n) => {
      const heading = document.querySelector<HTMLElement>(`#nav .directory-group:has(a[data-destination='${n}']) .grp`);
      if (!heading) throw new Error(`${n} is not in the directory`);
      return heading.innerText.trim();
    }, name);
    await browser.locator(`role=button[name="${title}"]`).first().click();
  }
  await target.click();
  await expect(browser.locator(`#page-${name}`)).toBeVisible();
}

export async function signIn(browser: Browser, username: string, password: string): Promise<void> {
  await browser.locator('input[name=username]').fill(username);
  await browser.locator('input[name=password]').fill(password);
  await browser.locator('form:has(input[name=password]) >> css=button, input[type=submit]').first().click();
}

/** The operator panel, signed in as the Owner unless someone else is given. */
export async function openPanel(browser: Browser, live: Live, { as, page = '', size }: { as?: Client; page?: string; size?: Size } = {}): Promise<void> {
  if (size) await browser.setViewport(size);
  await (as ?? await live.owner()).lend(browser);
  await browser.goto(`${live.adminUrl}/admin${page && `#${page}`}`);
  await expect(browser.locator('.page:not([hidden])')).toBeVisible();
}

/** Touch the middle of something, as a finger does. The page is on a touch screen after `log.touchScreen()`. */
export async function touch(log: PageLog, what: Locator): Promise<void> {
  await expect(what).toBeVisible();
  await what.scrollIntoView();
  const box = await what.boundingBox();
  if (!box) throw new Error('there is nothing to touch');
  await log.tap(box.x + box.width / 2, box.y + box.height / 2);
}
