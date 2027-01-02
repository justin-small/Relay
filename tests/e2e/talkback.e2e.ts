/** Talkback in the browser: the operator panel, the reading page, and the crew page. */
import type { Browser } from '@e2e-dev/web';
import { describe, expect } from 'e2e';
import { on, relay, type Json } from './support/live.ts';
import { onTokenScale } from './support/style-probe.ts';
import { clean, held, noSidewaysScroll, openPanel, PHONE, tab, test, until } from './support/test.ts';

/** What a lane says, as its stream sends it: forty lines, a reconnect that missed some (#879), a name, and a half-said line. */
const SAID = [
  { type: 'catchup', epoch: 'a1', reset: false },
  ...Array.from({ length: 40 }, (_, i) => ({ type: 'line', id: i + 1, seq: i + 1, ts: 1796660001 + i,
    text: `Camera ${i + 1}, hold that shot a moment longer please.`, speaker: i % 2 ? null : 'speaker_0', name: null })),
  { type: 'catchup', epoch: 'a1', reset: false, lost: 3 },
  { type: 'speakers', speakers: [{ id: 'speaker_0', name: 'Dana' }] },
  // an alert's matched words, counted in characters (the emoji is one)
  { type: 'delta', text: '\u{1F600} stand by now', marks: [[2, 10]] },
].map((e) => `data: ${JSON.stringify(e)}\n\n`).join('');

/** No lane can listen here (no mic, no key), so the feed's words are served to the page by the browser. */
const serve = (browser: Browser, url: string, more = '') => browser.route(url, (route) => route.fulfill({
  status: 200, contentType: 'text/event-stream', body: `retry: 60000\n\n${SAID}${more}` }));

const labelled = (browser: Browser, controls: string) => browser.evaluate(
  (s) => [...document.querySelectorAll<HTMLInputElement>(s)].every((c) => (c.labels?.length ?? 0) > 0), controls);

describe('the operator panel and the reading page', () => {
  const live = relay(on('talkback'));

  test('the operator panel section (#98), and its keyword alerts (#839)', async ({ browser, log }) => {
    const owner = await live.owner();
    const state = async () => (await owner.get('/api/admin/talkback')).json;
    await openPanel(browser, live, { page: 'talkback' });
    await expect(browser.locator('#tbLanes .lrow').first()).toBeVisible();
    await expect(browser.locator('#tbLanes .lrow .meter').first()).toHaveAttribute('role', 'meter');
    await expect(browser.locator('#tbLanes .lrow .meter').first()).toHaveAttribute('aria-label', /^Input level of /);
    await expect(browser.locator("#tbLanes .lrow button:has-text('Start')").first()).toBeVisible();
    const start = browser.locator('#tbLanes .lrow button').first();
    await expect(start).toHaveAttribute('aria-label', /^Start /);
    expect(await labelled(browser, '#tbLanes input[type=text], #tbLanes select'), 'every field has a label').toBe(true);
    await expect(browser.locator('#tbEmpty')).toContainText(/audio bus lane|audio bus is on/);
    await expect(browser.locator('#tbKey')).toHaveText(/^Transcription key:/);
    // Saved speakers and the opt-in voice matching arrived with #96, so only the local speech model stays out of the page.
    await expect(browser.locator('#page-talkback')).not.toContainText(/local model|whisper/i);
    await tab(browser, 'Speakers');
    await expect(browser.locator('#page-talkback')).toContainText(/saved speakers/i);
    await tab(browser, 'Lanes');
    await start.focus();
    expect(await browser.evaluate('document.activeElement.tagName'), 'the buttons take keyboard focus').toBe('BUTTON');
    await onTokenScale(browser);
    expect(await browser.evaluate(() => [...document.querySelectorAll('#page-talkback [hidden]')].filter((e) => e.getClientRects().length).map((e) => e.textContent)),
      'nothing marked hidden is drawn').toEqual([]);

    // a pick made after the page has refreshed itself is the one that is saved
    for (let i = 0; i < 2; i++) await browser.waitForResponse('**/api/admin/talkback');
    for (const pick of ['elevenlabs', '']) {
      await browser.locator("#tbLanes select[id$='-backend']").first().selectOption({ value: pick });
      await browser.locator('#tbSave').click();
      await expect(browser.locator('#tbSave')).toBeDisabled();
      expect((await state()).talk_lanes[0].settings.backend, 'the backend that is saved').toBe(pick);
    }

    // keyword alerts: added, shared (#840), edited, turned off and removed from the panel alone
    const save = async () => {
      await browser.locator('#tbAlertSave').click();
      await expect(browser.locator('#tbAlertSave')).toBeDisabled();
      return (await state()).alerts;
    };
    await tab(browser, 'Keywords');
    await browser.locator('#tbAlertAdd').click();
    await browser.locator('#tbAlerts input[type=text]').first().fill('Cue');
    await browser.locator('#tbAlerts textarea').fill('stand by\ngo');
    expect(await save()).toMatchObject([{ name: 'Cue', phrases: ['stand by', 'go'], enabled: true }]);
    expect(await labelled(browser, '#tbAlerts input, #tbAlerts textarea, #tbAlerts select'), 'every alert field has a label').toBe(true);
    await browser.locator("#tbAlerts label:has-text('Tell the rest of Relay') input").check();
    await browser.locator('#tbAlerts select').first().selectOption({ value: 'run:captions' });
    await browser.locator("#tbAlerts input[id$='-value']").fill('Main');
    expect(await save()).toMatchObject([{ share: true, action: { kind: 'run', target: 'captions', value: 'Main' } }]);
    await onTokenScale(browser, 'the alert');
    await browser.locator('#tbAlerts textarea').fill('emergency');
    await browser.locator('#tbAlerts .lrow input[type=checkbox]').first().uncheck();
    expect(await save()).toMatchObject([{ phrases: ['emergency'], enabled: false }]);
    await browser.locator("#tbAlerts button:has-text('Remove alert')").click();
    expect(await save()).toEqual([]);
    clean(log, 'the page', { requests: false });
  });

  for (const [label, width, height] of [['phone', 375, 812], ['tablet', 820, 1180], ['booth', 1920, 1080]] as const) {
    test(`the reading page on a ${label} (#97)`, async ({ browser, log }) => {
      await (await live.owner()).put('/api/admin/talkback/pin', { pin: '246810' });
      await browser.setViewport({ width, height });
      await serve(browser, '**/stream?stream=talkback*');
      await browser.goto(`${live.viewerUrl}/talkback`);
      await expect(browser.locator('#tbvLock')).toBeVisible();
      await expect(browser.locator('body')).not.toContainText('Camera');
      await browser.locator('#tbvPin').fill('000000');
      await browser.locator('#tbvLock button').first().click();
      await expect(browser.locator('#tbvErr')).not.toBeEmpty();
      await browser.locator('#tbvPin').fill('246810');
      await browser.locator('#tbvLock button').first().click();
      await expect(browser.locator('#tbvLines li').nth(39)).toBeAttached();
      await expect(browser.locator('#tbvLines li >> nth=0 >> .tbv-who')).toHaveText('Dana:');
      expect(await held(browser, '#tbvLines li:nth-child(2) .tbv-who'), 'an unplaced line has no name').toBe('');
      await expect(browser.locator('#tbvLines .tbv-missed')).toHaveText('3 lines were missed.');
      expect(await browser.evaluate(() => [...document.querySelectorAll('#tbvSay p')].map((p) => p.textContent)), 'lines already said are not read out').toEqual(['3 lines were missed.']);
      await expect(browser.locator('#tbvPartial mark')).toHaveText('stand by');
      await noSidewaysScroll(browser);

      const atBottom = () => until(browser, 'it is at the newest line', () => {
        const s = document.getElementById('tbvScroll')!;
        return s.scrollHeight - s.scrollTop - s.clientHeight < 40;
      });
      const size = () => browser.evaluate(() => parseFloat(getComputedStyle(document.querySelector('#tbvLines li')!).fontSize));
      await atBottom();
      const before = await size();
      expect(before, 'the text is large').toBeGreaterThanOrEqual(22);
      await browser.locator('#tbvBigger').click();
      expect(await size(), 'and can be made larger').toBeGreaterThan(before);
      await browser.evaluate("document.getElementById('tbvScroll').scrollTop = 0");
      await browser.locator('#tbvJump').click();
      await atBottom();
      await expect(browser.locator('#tbvJump')).toBeHidden();
      expect(log.errors).toEqual([]);
    });
  }

  test('naming a speaker on the operator panel', async ({ browser, log }) => {
    // no transcription backend runs here, so the page is given a voice to name
    const state = (await (await live.owner()).get('/api/admin/talkback')).json;
    Object.assign(state.talk_lanes[0], { speakers: [{ id: 'speaker_0', name: '' }], lines: [{ ts: 1, text: 'Stand by.', speaker: 'speaker_0' }] });
    const sent: Json[] = [];
    await browser.route('**/api/admin/talkback', (route) => route.fulfill({ json: state }));
    await browser.route('**/speakers/speaker_0', (route) => {
      sent.push(JSON.parse(route.request.postData!));
      return route.fulfill({ json: {} });
    });
    await openPanel(browser, live, { page: 'talkback' });
    await expect(browser.locator("#tbLanes li:has-text('Speaker 1: Stand by.')")).toBeVisible();
    const save = browser.locator("#tbLanes button:has-text('Save name')");
    await expect(save).toBeDisabled();
    await browser.locator("#tbLanes input[id$='-sp-speaker_0']").fill('Alex');
    await save.click();
    await expect(browser.locator("#tbLanes button:has-text('Saved')")).toBeVisible();
    expect(sent, 'the typed name is sent').toEqual([{ name: 'Alex' }]);
    expect(log.errors).toEqual([]);
  });
});

describe('the crew page', () => {
  const live = relay(on('talkback', 'crew'));

  test("a member's lanes (#843), and the same lane in the chat (#716)", async ({ browser, log }) => {
    const owner = await live.owner(), member = await live.user('member');
    const lane = (await owner.get('/api/admin/talkback')).json.talk_lanes[0].id;
    const who = (await member.get('/api/admin/me')).json.user.id;
    await owner.put(`/api/admin/talkback/lanes/${lane}/members`, { members: [] });
    await browser.setViewport(PHONE);
    await member.lend(browser);
    await serve(browser, '**/talkback/member/stream*');
    await browser.goto(`${live.adminUrl}/crew#talkback`);
    await expect(browser.locator('#tbvNone')).toBeVisible();
    await expect(browser.locator('#tbv')).not.toContainText('Camera');
    await owner.put(`/api/admin/talkback/lanes/${lane}/members`, { members: [who] });
    await browser.reload();
    await expect(browser.locator('#tbvLines li').nth(39)).toBeAttached();
    await expect(browser.locator('#tbvLines li >> nth=0 >> .tbv-who')).toHaveText('Dana:');
    await expect(browser.locator('#tbvLines .tbv-missed')).toHaveText('3 lines were missed.');
    await noSidewaysScroll(browser);
    expect(await browser.evaluate(() => [...document.querySelectorAll<HTMLElement>('[role=tab][aria-selected=true]')].map((t) => t.innerText.trim())),
      'only the Talkback tab is marked current').toEqual(['Talkback']);
    await browser.locator('[role=tab]:not([data-tab=talkback])').first().click();
    await expect(browser.locator('#tbvLines li')).toHaveCount(0);

    await serve(browser, '**/crew/api/chat/talkback*');
    await browser.locator('[role=tab][data-tab=chat]').click();
    await browser.locator('#chatChannel').selectOption({ value: `talkback:${lane}` });
    await expect(browser.locator('#chatList li').nth(39)).toBeAttached();
    await expect(browser.locator('#chatList li >> nth=0 >> .chat-who')).toHaveText(/^Dana · /);
    await expect(browser.locator('#chatList')).toContainText('3 lines were missed.');
    await expect(browser.locator('#chatList li[aria-hidden]')).toHaveCount(1); // the half-said line
    // the same, with the line then dropped unfinished (#877)
    await browser.locator('#chatChannel').selectOption({ value: 'team' });
    await browser.unroute('**/crew/api/chat/talkback*');
    await serve(browser, '**/crew/api/chat/talkback*', 'data: {"type": "delta", "text": ""}\n\n');
    await browser.locator('#chatChannel').selectOption({ value: `talkback:${lane}` });
    await expect(browser.locator('#chatList li').nth(40)).toBeAttached();
    await expect(browser.locator('#chatList li[aria-hidden]')).toHaveCount(0);
    await expect(browser.locator('#chatForm')).toBeHidden();
    await expect(browser.locator('#chatPush')).toBeHidden();
    await noSidewaysScroll(browser, 'the chat');
    await browser.locator('#chatChannel').selectOption({ value: 'team' });
    await expect(browser.locator('#chatForm')).toBeVisible();
    await expect(browser.locator('#chatList [data-ts]')).toHaveCount(0);
    expect(log.errors).toEqual([]);
  });

  test('two members ticked before the first has come back are both kept (#878)', async ({ browser }) => {
    const owner = await live.owner();
    await live.user('member');
    const members = async () => (await owner.get('/api/admin/talkback')).json.talk_lanes[0].members;
    const lane = (await owner.get('/api/admin/talkback')).json.talk_lanes[0].id;
    await owner.put(`/api/admin/talkback/lanes/${lane}/members`, { members: [] });
    await openPanel(browser, live, { page: 'talkback' });
    const boxes = "#tbLanes [role=group][aria-label^='Members of'] input";
    await expect(browser.locator(boxes).nth(1)).toBeAttached();
    await browser.evaluate((s) => [...document.querySelectorAll<HTMLInputElement>(s)].slice(0, 2).forEach((b) => b.click()) ?? null, boxes);
    await expect.poll(members).toHaveLength(2);
  });
});
