/**
 * What went wrong in a test's pages: script errors, console errors, and requests that were refused or failed. e2e records these in
 * its trace but does not hand them to a test, so this listens to the same browser over the DevTools protocol.
 */
import { ADDRESS } from './chromium.ts';

/** Long-lived streams are cut when a page is closed or reloaded; that is not a failure, and they never finish loading. */
const STREAMS = ['/stream', '/events', '/live/stream', '/ws', '/api/alerts/screen'];
const QUIET_MS = 200, SLOW_MS = 1500;

// eslint-disable-next-line @typescript-eslint/no-explicit-any -- the protocol's own messages
type Message = any;

export class PageLog {
  /** Uncaught exceptions. */
  errors: string[] = [];
  /** console.error, and what the browser itself reports there, such as a broken Content-Security-Policy. */
  console: string[] = [];
  /** Requests that failed, or were answered 400 or above. */
  failed: string[] = [];

  private readonly waiting = new Map<number, { done(result: Message): void; failed(why: Error): void }>();
  private readonly urls = new Map<string, string>();
  /** What is being loaded, and since when. */
  private readonly loading = new Map<string, number>();
  /** The pages listened to, and the session of each. */
  private readonly pages = new Map<string, Promise<string>>();
  private last = 0;
  private busyUntil = 0;
  private touch = false;

  private constructor(private readonly socket: WebSocket) {
    socket.addEventListener('message', ({ data }) => this.hear(JSON.parse(String(data))));
  }

  /** Listen to every tab of the browser context whose blank first page is titled `mark`. */
  static async of(mark: string): Promise<PageLog> {
    const about = await (await fetch(`${process.env[ADDRESS]}/json/version`)).json() as { webSocketDebuggerUrl: string };
    const socket = new WebSocket(about.webSocketDebuggerUrl);
    await new Promise((done, failed) => {
      socket.addEventListener('open', done, { once: true });
      socket.addEventListener('error', () => failed(new Error('the browser refused a second listener')), { once: true });
    });
    const log = new PageLog(socket);
    const { targetInfos } = await log.send('Target.getTargets');
    const mine = targetInfos.find((t: Message) => t.type === 'page' && t.title === mark);
    if (!mine) throw new Error("the test's page was not found in the browser");
    log.context = mine.browserContextId;
    await log.send('Target.setDiscoverTargets', { discover: true });
    await log.attach(mine.targetId);
    return log;
  }

  private context = '';

  /** Listen to a page, once, however many times it is announced. */
  private attach(targetId: string): Promise<string> {
    let page = this.pages.get(targetId);
    if (!page) this.pages.set(targetId, page = this.listen(targetId));
    return page;
  }

  private async listen(targetId: string): Promise<string> {
    const { sessionId } = await this.send('Target.attachToTarget', { targetId, flatten: true });
    await Promise.all([...['Runtime.enable', 'Log.enable', 'Network.enable'].map((m) => this.send(m, {}, sessionId)),
      this.touch ? this.send('Emulation.setTouchEmulationEnabled', { enabled: true }, sessionId) : undefined]);
    return sessionId;
  }

  private send(method: string, params: Message = {}, sessionId?: string): Promise<Message> {
    const id = ++this.last;
    this.socket.send(JSON.stringify({ id, method, params, sessionId }));
    return new Promise((done, failed) => this.waiting.set(id, { done, failed }));
  }

  private hear({ id, method, params, result, error }: Message): void {
    if (id !== undefined) {
      const waiter = this.waiting.get(id);
      this.waiting.delete(id);
      if (error) waiter?.failed(new Error(error.message));
      else waiter?.done(result);
      return;
    }
    const handler = this.events[method];
    if (handler) handler(params);
  }

  private settle(requestId: string): void {
    if (this.loading.delete(requestId)) this.busyUntil = Date.now() + QUIET_MS;
  }

  private readonly events: Record<string, (p: Message) => void> = {
    // A page the test opens later, or one that is gone before it could be listened to.
    'Target.targetCreated': ({ targetInfo: t }) => {
      if (t.type === 'page' && t.browserContextId === this.context) this.attach(t.targetId).catch(() => this.pages.delete(t.targetId));
    },
    'Runtime.exceptionThrown': ({ exceptionDetails: e }) => this.errors.push(e.exception?.description ?? e.text),
    'Runtime.consoleAPICalled': ({ type, args }) => {
      if (type === 'error') this.console.push(args.map((a: Message) => a.value ?? a.description ?? '').join(' '));
    },
    'Log.entryAdded': ({ entry }) => {
      if (entry.level === 'error' && !isStream(entry.url ?? '') && !entry.url?.endsWith('/favicon.ico')) this.console.push(`${entry.text} ${entry.url ?? ''}`.trim());
    },
    'Network.requestWillBeSent': ({ requestId, request, type }) => {
      if (type === 'Document') this.loading.clear(); // what the page before it asked for went with it, often with no word
      this.urls.set(requestId, request.url);
      // A `since` is a long poll: it is answered when there is news.
      if (!isStream(request.url) && /^https?:/.test(request.url) && !request.url.includes('since=')) this.loading.set(requestId, Date.now());
    },
    'Network.responseReceived': ({ requestId, response }) => {
      if (response.mimeType === 'text/event-stream') this.settle(requestId);
      if (response.status >= 400 && !response.url.endsWith('/favicon.ico')) this.failed.push(`${response.url} ${response.status}`);
    },
    'Network.loadingFinished': ({ requestId }) => this.settle(requestId),
    'Network.loadingFailed': ({ requestId, errorText }) => {
      this.settle(requestId);
      const url = this.urls.get(requestId) ?? '';
      if (!isStream(url) && !url.endsWith('/favicon.ico')) this.failed.push(`${url} (${errorText})`);
    },
  };

  clear(): void {
    this.errors = [];
    this.console = [];
    this.failed = [];
  }

  /**
   * Until the page has loaded what it asks for, and has asked for nothing more for a moment. It does not wait for an answer that
   * takes long (Relay looking around the network), and a page that asks without end is looked at as it is.
   */
  async quiet(): Promise<void> {
    const until = Date.now() + 5000;
    this.busyUntil = Date.now() + QUIET_MS;
    const waiting = () => [...this.loading.values()].some((asked) => Date.now() - asked < SLOW_MS);
    while ((waiting() || Date.now() < this.busyUntil) && Date.now() < until) {
      await new Promise((done) => setTimeout(done, 20));
    }
  }

  /** From now on the pages are on a touch screen. */
  async touchScreen(): Promise<void> {
    this.touch = true;
    await Promise.all([...this.pages.values()].map(async (page) => this.send('Emulation.setTouchEmulationEnabled', { enabled: true }, await page)));
  }

  /** One finger, down and up, on the test's first page. */
  async tap(x: number, y: number): Promise<void> {
    const sessionId = await [...this.pages.values()][0];
    await this.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] }, sessionId);
    await this.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] }, sessionId);
  }

  close(): void { this.socket.close(); }
}

function isStream(url: string): boolean {
  return URL.canParse(url) && STREAMS.some((part) => new URL(url).pathname.includes(part));
}
