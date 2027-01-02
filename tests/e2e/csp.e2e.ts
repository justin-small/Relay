/**
 * No page breaks the Content-Security-Policy it is sent: the panel, the crew pages, the viewer pages and the overlay (#691). The
 * rest of the server's hardening needs no browser and is in tests/test_rust_hardening.py.
 */
import { expect } from 'e2e';
import { on, relay } from './support/live.ts';
import { goTo, openPanel, test } from './support/test.ts';

const PANEL = ['health', 'audio', 'audiobus', 'targets', 'panels', 'alerts', 'urls', 'overlay', 'recordings', 'schedules', 'blocklist',
  'credentials', 'appearance', 'aimodels', 'users', 'audit', 'modules', 'network', 'connections', 'helpers', 'spare', 'security'];
const VIEWER = ['/', '/transcription', '/translation', '/both', '/present', '/status', '/tally', '/overlay'];
const live = relay(on('signage', 'crew'));

/** The browser reports each thing a policy stopped on the console. */
const refused = (log: { console: string[] }) => log.console.filter((text) => text.includes('Content Security Policy'));

test('the operator panel', async ({ browser, log }) => {
  await openPanel(browser, live);
  for (const page of PANEL) {
    await goTo(browser, page);
    await log.quiet();
    expect.soft(refused(log), page).toEqual([]);
  }
});

test('the crew and viewer pages', async ({ browser, log }) => {
  await (await live.owner()).lend(browser);
  // The join page is on the crew module's own port, where phones are sent.
  const join = `http://127.0.0.1:${live.config().crew.join_port}/crew-join`;
  for (const address of [`${live.adminUrl}/crew`, join, ...VIEWER.map((path) => live.viewerUrl + path)]) {
    log.clear();
    await browser.goto(address);
    await log.quiet();
    expect.soft(log.failed.filter((f) => f.startsWith(`${address} `)), `${address} loads`).toEqual([]);
    expect.soft(refused(log), address).toEqual([]);
  }
});

test('the Security page lists every protection, and nothing refused yet', async ({ browser }) => {
  await openPanel(browser, live, { page: 'security' });
  await expect.poll(() => browser.evaluate(() => [...document.querySelectorAll('#secProtections tr td:nth-child(2)')].map((td) => td.textContent)))
    .toEqual(Array(8).fill('On'));
  await expect(browser.locator('#secCounts')).toContainText('Nothing has been refused');
});

test('a script injected into a page does not run, and the browser says so', async ({ browser, log }) => {
  await browser.goto(`${live.viewerUrl}/status`);
  await log.quiet();
  expect(await browser.evaluate(() => {
    const s = document.createElement('script');
    s.textContent = 'window.__injected = 1';
    document.body.appendChild(s);
    return '__injected' in window;
  })).toBe(false);
  await expect.poll(() => refused(log).length, { message: 'the refusal is reported, so the tests above would see one' }).toBeGreaterThan(0);
});
