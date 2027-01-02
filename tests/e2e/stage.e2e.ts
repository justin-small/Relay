/** What the stage sees: the stage timer (#1206, #1234) and the stage view (#1209). */
import { describe, expect } from 'e2e';
import { on, relay, type Json } from './support/live.ts';
import { clean, held, openPanel, test, until } from './support/test.ts';

const BAND = 'Please bring the band back on stage now';

describe('stage timer', () => {
  const live = relay(on('stage_timer'));
  const act = async (action: string, body: Json = {}) => (await live.owner()).post(`/api/admin/stage-timer/do/${action}`, body);
  const SCREEN = '/static/modules/stage_timer/screen.html';

  // The text itself is measured, as well as its box: digits that run out of the box would be cropped.
  const cropped = () => ['label', 'clock', 'message'].filter((id) => {
    const el = document.getElementById(id)!, text = document.createRange();
    text.selectNodeContents(el);
    const t = text.getBoundingClientRect(), b = el.getBoundingClientRect();
    return !(t.width > 0 && t.left >= 0 && t.right <= innerWidth && b.top >= 0 && b.bottom <= innerHeight);
  });

  for (const text of ['Wrap up', `${BAND} and hold the last song until the video has finished`]) {
    test(`every clock fits every screen, with a message of ${text.length} letters (#1206)`, async ({ browser }) => {
      await browser.goto(live.viewerUrl + SCREEN);
      await act('message', { text });
      for (const [shows, seconds, over] of [['9:59', 599, 0], ['1:00:00', 3600, 0], ['10:00:00', 36000, 0], ['+12:00', 0, 720], ['+10:00:00', 0, 36000]] as const) {
        await act('set', { seconds, label: 'Sermon' });
        if (over) await act('add', { seconds: -over });
        await expect.poll(() => held(browser, '#clock')).toBe(shows);
        for (const [width, height] of [[320, 568], [390, 844], [768, 1024], [1024, 768], [1440, 900], [1920, 1080]] as const) {
          await browser.setViewport({ width, height });
          // the page fits itself again when the browser tells it of the new size, a moment after the change
          await until(browser, `it is ${width} wide`, `innerWidth === ${width}`);
          await expect.poll(() => browser.evaluate(cropped), { message: `${shows}: what is cropped at ${width}` }).toEqual([]);
        }
      }
    });
  }

  for (const role of ['operator', 'viewer'] as const) {
    test(`${role}: the editor has the server's range, and says who may use it (#1206)`, async ({ browser, log }) => {
      const sent: Json[] = [];
      await browser.route('**/do/set', (route) => {
        sent.push(JSON.parse(route.request.postData!));
        return route.continue();
      });
      await openPanel(browser, live, { as: await live.user(role), page: 'stagetimer', size: { width: 1280, height: 900 } });
      // the first reading has been drawn; the note itself is on another of the page's tabs
      await until(browser, 'the first reading is drawn', () => !document.getElementById('stTimesNote')!.hidden);
      expect(await browser.locator('#stReadOnly').isVisible(), 'told that it is read-only').toBe(role === 'viewer');
      expect(await browser.locator('#stSet').isEnabled(), 'may set the clock').toBe(role === 'operator');
      await expect(browser.locator('#stCopy')).toBeEnabled();
      const [base] = (await (await live.owner()).get('/api/admin/urls')).json.urls;
      await expect.poll(() => browser.evaluate<string>("document.getElementById('stScreen').href")).toContain(base);
      if (role === 'operator') {
        const minutes = browser.locator('#stMinutes');
        for (const wrong of ['601', '', '-1', '600.5']) {
          await minutes.fill(wrong);
          await browser.locator('#stSet').click();
          await expect(browser.locator('#stErr')).toHaveText('Enter from 0 to 600 minutes. The clock was not changed.');
          await expect(minutes).toHaveAttribute('aria-invalid', 'true');
        }
        expect(sent, 'nothing was sent for those').toEqual([]);
        for (const [right, seconds] of [['600', 36000], ['1.5', 90]] as const) {
          await minutes.fill(right);
          const answer = browser.waitForResponse('**/do/set');
          await browser.locator('#stSet').click();
          expect((await (await answer).json() as Json).held, `${right} minutes`).toBe(seconds);
        }
        await expect(browser.locator('#stErr')).toBeHidden();
      }
      clean(log, 'the page', { requests: false });
    });
  }

  test('the stage can read that Relay is gone, and that a restart cleared the clock (#1234)', async ({ browser }) => {
    await act('set', { seconds: 600, label: 'Sermon' });
    await act('start');
    await act('message', { text: BAND });
    await browser.setViewport({ width: 1920, height: 1080 });
    await browser.goto(live.viewerUrl + SCREEN);
    await expect(browser.locator('#message')).toHaveText(BAND);
    const left = () => browser.evaluate(() => {
      const [m, s] = document.getElementById('clock')!.textContent!.split(':');
      return Number(m) * 60 + Number(s);
    });
    const colour = () => browser.evaluate("getComputedStyle(document.getElementById('clock')).color");
    const plain = await colour();
    await live.halt();
    await until(browser, 'it says Relay is gone', "document.querySelector('main').dataset.link === 'lost'");
    expect(await colour(), 'the digits go grey').not.toBe(plain);
    const before = await left();
    await expect.poll(left, { message: 'and are still counted' }).toBeLessThan(before);
    expect(await left()).toBeGreaterThan(500);
    await expect(browser.locator('#message')).toBeVisible();
    for (const [width, height] of [[320, 568], [1024, 768], [1920, 1080]] as const) {
      await browser.setViewport({ width, height });
      await until(browser, `it all fits at ${width}`, `innerWidth === ${width} && ['label', 'clock', 'message', 'link'].every(id => {
        const b = document.getElementById(id).getBoundingClientRect();
        return b.width > 0 && b.left >= 0 && b.right <= innerWidth && b.top >= 0 && b.bottom <= innerHeight; })`);
    }
    expect(await browser.evaluate<number>("parseFloat(getComputedStyle(document.getElementById('link')).fontSize) / innerHeight"),
      'the part of the height the warning takes: large enough for a room').toBeGreaterThan(0.04);
    await live.run();
    await until(browser, 'it says the clock was cleared', "document.querySelector('main').dataset.link === 'cleared'");
    await expect(browser.locator('#clock')).toHaveText('0:00');
    await expect(browser.locator('#link')).toHaveText('Relay restarted and cleared the clock.');
    await expect(browser.locator('#message')).toBeHidden();
  });
});

describe('the stage view', () => {
  const live = relay({ ...on('propresenter'), propresenter: { enabled: true, view: { public: true },
    computers: [{ id: 'p1', name: 'Main', host: '127.0.0.1', port: 1 }] } });

  test('LIVE only for a slide Relay has just said is up (#1209)', async ({ browser, log }) => {
    await browser.setViewport({ width: 390, height: 844 });
    await browser.goto(`${live.viewerUrl}/stage`);
    const says = async (what: string, label: string) => {
      await expect.poll(() => held(browser, '.sv-state strong'), { message: `it says ${what || 'nothing'}` }).toBe(what);
      expect([await held(browser, '.sv-current .sv-label'), await browser.locator('.sv-state').isVisible(), await browser.locator('.sv-next').isVisible()],
        `${what || 'live'}: the pane's label and the state shown`).toEqual([label, what !== '', what === '']);
    };
    await says('Waiting for ProPresenter', 'Slide'); // the real server, with nothing at that address
    const unreachable = (await live.viewer().get('/api/stage/live')).json;
    const up = { ...unreachable, connected: true, live: true, title: 'Great Song', part: '', slide_number: 1, slide_count: 3,
      current: { text: 'line one', image: '' }, next: { text: 'line two', image: '' } };
    let now: Json;
    await browser.route('**/api/stage/live', (route) => {
      if (now === 'lost') return route.abort();
      return now === 'off' ? route.fulfill({ status: 404, json: {} }) : route.fulfill({ json: now });
    });
    for (const [next, what] of [[{ ...up, live: false }, 'No slide is up'], [up, ''], [unreachable, 'Waiting for ProPresenter'], [up, ''],
      ['lost', 'Not hearing from Relay'], [up, ''], ['off', 'This view is switched off'],
      [{ ...up, configured: false }, 'ProPresenter is not set up']] as [Json, string][]) {
      now = next;
      await says(what, what ? 'Slide' : 'Live');
    }
    expect(log.errors).toEqual([]);
  });
});
