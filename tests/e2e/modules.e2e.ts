/** What a few modules' pages do, each on a Relay of its own. */
import { createServer, type AddressInfo, type Server } from 'node:net';
import { afterAll, beforeAll, describe, expect } from 'e2e';
import { on, relay } from './support/live.ts';
import { clean, held, openPanel, PHONE, tab, test } from './support/test.ts';

describe('remote crew and NDI', () => {
  const live = relay(on('ndi', 'intercom', 'intercom_remote'));

  test("remote crew: feed a main-bus lane into a channel's mix (#616)", async ({ browser, log }) => {
    const feeds = () => live.config().intercom_remote?.feeds;
    await (await live.owner()).post('/api/admin/intercom/channels', { name: 'Stage' });
    await openPanel(browser, live, { page: 'intercom-remote' });
    await tab(browser, 'Program feed');
    await expect(browser.locator('#irFeedAdd select').first()).toBeVisible();
    await expect(browser.locator('#irMixer')).toContainText('0 of 32 mixer lanes in use');
    await browser.locator('#irFeedAdd select').nth(1).selectOption({ value: '3' });
    await browser.locator('#irFeedAdd input').fill('-6');
    await browser.locator('#irFeedAdd button').click();
    const row = browser.locator('#irFeeds tbody tr');
    for (const said of ['Stage', 'Lane 3', 'Waiting for a remote phone']) await expect(row).toContainText(said);
    await expect(browser.locator('#irFeeds tbody tr input')).toHaveValue('-6');
    expect(feeds(), "it was saved in the module's settings").toEqual([{ channel: 1, lane: 3, gain_db: -6 }]);
    await browser.reload();
    await tab(browser, 'Program feed');
    await expect(row).toContainText('Lane 3');
    await browser.locator('#irFeeds tbody tr button').click();
    await expect(row).toHaveCount(0);
    expect(feeds(), 'removing it clears the setting').toEqual([]);
    clean(log, 'the page', { requests: false });
  });

  test('NDI: a feed is added from the Going out tab (#1048)', async ({ browser, log }) => {
    await openPanel(browser, live, { page: 'ndi' });
    await tab(browser, 'Going out');
    // A feed can only be added where the NDI runtime is installed, which no CI runner has.
    if ((await (await live.owner()).get('/api/admin/ndi')).json.available) {
      await browser.locator('#ndiRtName').fill('Lobby TV');
      await browser.locator('#ndiRtAdd').click();
      await expect(browser.locator('#ndiRtNone')).toBeHidden();
      expect(live.config().ndi.router_outputs).toMatchObject([{ name: 'Lobby TV' }]);
      await expect(browser.locator('#ndiRtGrid')).toBeVisible();
    } else {
      console.log('no NDI runtime here: adding a feed was not checked');
    }
    clean(log, 'the page', { requests: false });
  });
});

describe('Videohub', () => {
  /** A two by two Videohub on a port of its own: it sends its status to whoever connects, and listens. */
  const PRELUDE = 'PROTOCOL PREAMBLE:\nVersion: 2.8\n\n'
    + 'VIDEOHUB DEVICE:\nDevice present: true\nModel name: Blackmagic Smart Videohub\nVideo inputs: 2\nVideo outputs: 2\n\n'
    + 'INPUT LABELS:\n0 Camera 1\n1 Camera 2\n\nOUTPUT LABELS:\n0 Main\n1 Overflow\n\n'
    + 'VIDEO OUTPUT LOCKS:\n0 U\n1 U\n\nVIDEO OUTPUT ROUTING:\n0 0\n1 1\n\nEND PRELUDE:\n\n';
  let hub: Server;
  beforeAll(async () => {
    hub = createServer((peer) => {
      peer.on('error', () => peer.destroy());
      peer.on('data', (said) => peer.write('ACK\n\n'.repeat(said.toString().split('\n\n').length - 1)));
      peer.write(PRELUDE);
    });
    await new Promise<void>((done) => hub.listen(0, '127.0.0.1', done));
  });
  const live = relay(() => ({ ...on('blackmagic'), blackmagic: { devices: [
    { id: 'hub', name: 'Hub', kind: 'videohub', host: '127.0.0.1', port: (hub.address() as AddressInfo).port, enabled: true }] } }));
  afterAll(() => { hub.close(); });

  test('the side panel is drawn once a preset is saved (#1048)', async ({ browser, log }) => {
    const owner = await live.owner();
    await expect.poll(async () => (await owner.get('/api/admin/blackmagic')).json.connected, { message: 'the router connects' }).toBe(1);
    const made = await owner.post('/api/admin/blackmagic/videohub/presets', { device: 'hub', name: 'Sunday' });
    expect(made.devices[0].presets[0].outputs, 'it says how many outputs it holds').toBe(2);
    await openPanel(browser, live, { page: 'blackmagic' });
    await expect(browser.locator('#bmDrawer >> text=All routes, presets and labels')).toBeVisible();
    expect(await held(browser, '#bmDrawer')).toContain('2 outputs');
    clean(log, 'the page', { requests: false });
  });
});

describe('parent paging', () => {
  const live = relay(on('parent_paging'));

  test("a room page's warning goes once a read works again", async ({ browser, log }) => {
    const owner = await live.owner();
    const { room } = await owner.post('/api/admin/parent-paging/rooms', { location_id: '301', name: 'Room 3' });
    const { path } = (await owner.get(`/api/admin/parent-paging/rooms/${room.id}/link`)).json;
    const good = { room: 'Room 3', mode: 'queue', note: '', pages: [], kids: [{ id: '1', name: 'Emma S.', code: 'X7K', page: '' }] };
    let reads = 0;
    await browser.route('**/paging/*/state', (route) => route.fulfill({ json: reads++ ? good : { ...good, note: 'Could not reach Planning Center.' } }));
    await browser.setViewport(PHONE);
    await browser.goto(live.adminUrl + path);
    await expect(browser.locator('#note')).toBeVisible();
    await browser.locator('text=Page parent').first().click();
    await browser.evaluate("document.dispatchEvent(new Event('visibilitychange'))"); // the page reads again
    await expect(browser.locator('#note')).toBeHidden();
    await expect(browser.locator("button:has-text('Page X7K')"), 'the question is still open after the read').toHaveCount(1);
    expect(log.errors).toEqual([]);
  });
});

describe('UPS', () => {
  const live = relay({ ...on('ups'), ups: { button: 'Power', community: 'a'.repeat(8) } });

  test('a button that does not exist is named, and the saved community can be cleared (#1052)', async ({ browser, log }) => {
    await openPanel(browser, live, { page: 'ups' });
    await browser.locator('text=Watched units').first().click();
    await expect(browser.locator('#upsNoButton')).toContainText('named Power');
    await expect(browser.locator('#upsButton')).toHaveValue('Power'); // it stays picked, to be changed by choice
    await browser.locator('#upsButton').selectOption({ value: '' });
    await browser.locator('#upsForget').check();
    await browser.locator('#upsSave').click();
    await expect(browser.locator('#upsNoButton')).toBeHidden();
    expect((await (await live.owner()).get('/api/admin/ups')).json.has_community, 'the community is cleared').toBe(false);
    clean(log, 'the page', { requests: false });
  });
});

describe('panels', () => {
  const live = relay();

  test('feeds changed at the screen can be put back, and a layout offers its timer settings', async ({ browser, log }) => {
    const owner = await live.owner(), screen = live.viewer(), id = 'a'.repeat(32);
    const report = { id, name: 'Lobby', version: '0.2.0', panes: 4, feeds: [{ stream: 'status' }] };
    await screen.ask('POST', '/api/panels/checkin', report);
    await owner.post(`/api/admin/panels/${id}`, { feeds: [{ stream: 'status' }] });
    await screen.ask('POST', '/api/panels/checkin', { ...report, feed_rev: 1 });
    await screen.ask('POST', '/api/panels/checkin', { ...report, feed_rev: 1, feeds: [{ stream: 'transcription' }] });
    const lobby = browser.locator('#page-panels >> text=Lobby').first();
    await openPanel(browser, live, { page: 'panels', size: { width: 1280, height: 900 } });
    await lobby.click();
    await browser.locator("label:has-text('Put back the feeds set here') input").check();
    const sent = browser.waitForRequest((r) => r.method === 'POST' && r.url.endsWith(id));
    await browser.locator("#dFoot button:has-text('Save')").click();
    expect(JSON.parse((await sent).postData!).feeds, 'the same feed is sent again').toEqual([{ stream: 'status' }]);
    await lobby.click();
    await browser.locator("label:has-text('Layout') input").check();
    await expect(browser.locator("h3:has-text('Timers')")).toBeHidden(); // no clock in it
    await owner.post(`/api/admin/panels/${id}`, { feeds: [{ stream: 'clock', at: [0, 0, 6, 4] }, { stream: 'status', at: [6, 0, 6, 4] }] });
    await browser.reload();
    await lobby.click();
    await expect(browser.locator("h3:has-text('Timers')")).toBeVisible();
    clean(log, 'the page', { requests: false });
  });
});
