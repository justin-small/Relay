/**
 * What an operator does on a Sunday, done in the browser on a made-up church with fake gear (tests/_church.py), and then asked of
 * the fake gear: did it get there, and does the page say so? Python runs the church, as `python tests/visual.py serve` does by
 * hand; its ports are fixed, so nothing else may run it at the same time. docs/visual-testing.md.
 */
import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import type { Browser } from '@e2e-dev/web';
import { afterAll, beforeAll, expect } from 'e2e';
import { PASSWORD, type Json } from './support/live.ts';
import { ROOT } from './support/server.ts';
import { clean, signIn, test } from './support/test.ts';

const PANEL = 'https://127.0.0.1:46201', WATCH = 'http://127.0.0.1:46200', GEAR = 'http://127.0.0.1:46100';
const SOON = { timeout: 15_000 }; // a fake that went away is asked again with a growing wait

let church: ChildProcess;
const atExit = () => { church?.kill('SIGINT'); };
beforeAll(async () => {
  test.setTimeout(900_000); // a cold build compiles every dependency
  const own = join(ROOT, '.venv/bin/python');
  let said = '';
  church = spawn(process.env.PYTHON ?? (existsSync(own) ? own : 'python3'), ['tests/visual.py', 'serve'], { cwd: ROOT, stdio: ['ignore', 'pipe', 'pipe'] });
  process.on('exit', atExit);
  await new Promise<void>((open, failed) => {
    const hear = (text: Buffer) => {
      said = (said + text).slice(-8000);
      if (said.includes('Ctrl+C stops it')) open();
    };
    church.stdout!.on('data', hear);
    church.stderr!.on('data', hear);
    church.once('error', failed);
    church.once('exit', () => failed(new Error(`the church did not open:\n${said}`)));
  });
});
afterAll(async () => {
  process.off('exit', atExit);
  if (church.exitCode !== null) return;
  const gone = new Promise((done) => church.once('exit', done));
  church.kill('SIGINT'); // it closes the server and the fake gear itself
  await gone;
});

const fake = async (device: string): Promise<Json> =>
  ((await (await fetch(`${GEAR}/state`)).json()) as Json[]).find((d) => d.id === device).state;
/** Press a button of the fake gear's own page. */
async function act(device: string, action: string): Promise<void> {
  const said = await fetch(`${GEAR}/act/${device}/${action}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{"value": ""}' });
  if (!said.ok) throw new Error(`the fake ${device} refused ${action}: ${said.status} ${await said.text()}`);
}

/** A page of the panel, signed in as the Owner. */
async function open(browser: Browser, page: string): Promise<void> {
  await browser.emulateMedia({ reducedMotion: 'reduce' });
  await browser.goto(`${PANEL}/admin#${page}`);
  await signIn(browser, 'owner', PASSWORD);
  await expect(browser.locator('#nav')).toBeVisible();
  await browser.goto(`${PANEL}/admin#${page}`);
  await expect(browser.locator(`#page-${page}`)).toBeVisible();
}

test('sign in', async ({ browser, log, screen }) => {
  await browser.goto(`${PANEL}/admin`);
  await screen.getByLabel('Username').fill('owner');
  await screen.getByLabel('Password').fill('not the password');
  await screen.getByRole('button', 'Sign in').click();
  await expect(screen.getByRole('alert')).toBeVisible();
  log.clear(); // the browser reports the refusal, which was wanted
  await screen.getByLabel('Password').fill(PASSWORD);
  await screen.getByRole('button', 'Sign in').click();
  await expect(browser.locator('#nav')).toBeVisible();
  clean(log);
});

test('switch the program camera', async ({ browser, log }) => {
  await open(browser, 'blackmagic');
  const camera = browser.locator('#page-blackmagic [data-act="pgm:3"]').first();
  await camera.click();
  await expect.poll(async () => (await fake('atem')).program).toBe(3);
  await expect(camera).toHaveAttribute('class', 'hw-btn pgm');
  clean(log);
});

test('change the OBS scene', async ({ browser, log }) => {
  await open(browser, 'obs');
  const scene = browser.locator('#page-obs').getByRole('button', 'Worship');
  await scene.click();
  await expect.poll(async () => (await fake('obs')).program).toBe('Worship');
  await expect(scene).toHaveAttribute('aria-current', 'true');
  clean(log);
});

test('show the next slide', async ({ browser, log }) => {
  await open(browser, 'ppcontrol');
  const slides = browser.locator('#page-ppcontrol .ppcue');
  await expect(slides.nth(0)).toHaveAttribute('class', 'ppcue live');
  await browser.locator('#pcNext').click();
  await expect.poll(async () => (await fake('propresenter')).slide).toBe(1);
  await expect(slides.nth(1)).toHaveAttribute('class', 'ppcue live');
  clean(log);
});

test('fire a lighting cue', async ({ browser, log }) => {
  const before = await fake('lightkey');
  await open(browser, 'lighting');
  await browser.locator('#page-lighting .rl-press').filter({ hasText: 'Strobe' }).first().click();
  await expect.poll(() => fake('lightkey')).not.toEqual(before);
  clean(log);
});

test('mute the pastor', async ({ browser, log }) => {
  await open(browser, 'audio_mixers');
  await expect(browser.locator("#page-audio_mixers .ammute[data-on='0']").first()).toBeVisible();
  const pastor = await browser.evaluate<number>("[...document.querySelectorAll('#page-audio_mixers .ammute')].findIndex(b => b.dataset.on === '0')");
  const mute = browser.locator('#page-audio_mixers .ammute').nth(pastor);
  await mute.click();
  await expect.poll(async () => (await fake('yamaha'))['channel 1 on']).toBe('0');
  await expect(mute).toHaveText('Muted');
  clean(log);
});

test('flash an alert: one phone sends it, another sees it on, and the first stops it', async ({ browser, log, screen }) => {
  const button = browser.locator('.alert-btn').filter({ hasText: 'Speed up' });
  await browser.goto(`${WATCH}/alert`);
  const drums = (await browser.tabs())[0]!;
  // The singer's page is open before the drums are named: the two share a browser, and a page reads its name as it opens.
  const singer = await browser.newTab();
  await singer.activate();
  await browser.goto(`${WATCH}/alert`);
  await expect(button).toBeVisible();
  await drums.activate();
  await screen.getByLabel('Who are you?').fill('Drums');
  await screen.getByRole('button', 'Save').click();
  await button.click();
  await singer.activate();
  await expect(button).toHaveAttribute('aria-pressed', 'true');
  await expect(button).toContainText('from Drums');
  await drums.activate();
  // Relay takes a second tap within 0.8 s (PRESS_GAP_S) for a slip of the finger.
  await expect(button).toContainText(/1:5[0-8] left/);
  await button.click();
  await singer.activate();
  await expect(button).toHaveAttribute('aria-pressed', 'false');
  clean(log);
});

test('add a schedule', async ({ browser, log }) => {
  await open(browser, 'schedules');
  await browser.locator('#schedAdd').click();
  await browser.locator('#schedName').fill('Christmas Eve');
  // A schedule that starts the captions counts as in use, and Relay does not delete one of those.
  await browser.locator('#schedEngine').uncheck();
  await browser.locator('#schedSave').click();
  const row = browser.locator('#schedList tr').filter({ hasText: 'Christmas Eve' });
  await expect(row).toBeVisible();
  await browser.reload();
  await expect(row).toBeVisible();
  await browser.locator('#schedList .schedname').filter({ hasText: 'Christmas Eve' }).click();
  await browser.locator('#schedDelete').click();
  await browser.locator('dialog[open] button').first().click();
  await expect(row).toHaveCount(0);
  clean(log);
});

test('lose a device and get it back', async ({ browser, log }) => {
  await open(browser, 'obs');
  const scene = browser.locator('#page-obs').getByRole('button', 'Walk-in');
  await expect(scene).toBeEnabled();
  await act('obs', 'offline');
  try {
    // The button goes, or is there and cannot be pressed.
    await expect.poll(async () => (await scene.count()) > 0 && (await scene.isEnabled()), SOON).toBe(false);
  } finally {
    await act('obs', 'online');
  }
  await expect(scene).toBeEnabled(SOON);
  clean(log);
});
