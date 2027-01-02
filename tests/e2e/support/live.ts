/**
 * A running Relay for a test to open in the browser: tests/_live.py, for the e2e tests. Each one is the program a user runs, on
 * throwaway ports in a throwaway home, with an account of each role made through the Owner's own API.
 */
import { spawn, type ChildProcess } from 'node:child_process';
import { closeSync, existsSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { request as http } from 'node:http';
import { request as https } from 'node:https';
import { devNull, tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as pause } from 'node:timers/promises';
import type { Browser } from '@e2e-dev/web';
import { afterAll, beforeAll } from 'e2e';
import { freePort } from './chromium.ts';
import { BINARY, ROOT } from './server.ts';

export const PASSWORD = 'correct horse battery';
const TEMPORARY = 'temporary pass 2468';

export type Role = 'member' | 'viewer' | 'operator' | 'admin' | 'owner';
// eslint-disable-next-line @typescript-eslint/no-explicit-any -- what the server answers is checked by the test that reads it
export type Json = any;
type Config = Record<string, Json>;

/**
 * The tests load the panel far faster than any person, so a fast machine used to run into the request limits (429) and fail
 * somewhere at random. Five to ten times the defaults leaves room for that and still stops a page that asks without end. The
 * limits themselves are tested in tests/test_rust_hardening.py.
 */
const ROOMY = { rate: { default: [6000, 60], operator: [24000, 60], login: [1000, 60] } };
/** The modules with a port of their own, and the setting that holds it. */
const LISTENERS = { crew: 'join_port', signage: 'port', cameras: 'share_port' } as const;

export const on = (...modules: string[]): Config => ({ modules: Object.fromEntries(modules.map((id) => [id, { enabled: true }])) });

export interface Reply {
  status: number;
  text: string;
  json: Json;
}

/** Someone signed in on the operator panel (or nobody, on either port). It keeps its cookies. */
export class Client {
  readonly cookies = new Map<string, string>();
  constructor(readonly url: string, private readonly ca?: Buffer) {}

  ask(method: string, path: string, body?: Json, form = false): Promise<Reply> {
    const sent = body === undefined ? undefined : form ? new URLSearchParams(body).toString() : JSON.stringify(body);
    const headers: Record<string, string> = { cookie: [...this.cookies].map(([k, v]) => `${k}=${v}`).join('; ') };
    if (sent !== undefined) headers['content-type'] = form ? 'application/x-www-form-urlencoded' : 'application/json';
    return new Promise((done, failed) => {
      const asked = (this.ca ? https : http)(this.url + path, { method, headers, ca: this.ca, timeout: 10_000 }, (answer) => {
        for (const line of answer.headers['set-cookie'] ?? []) {
          const [name, ...value] = (line.split(';')[0] as string).split('=');
          this.cookies.set(name as string, value.join('='));
        }
        let text = '';
        answer.setEncoding('utf8').on('data', (part) => { text += part; }).once('error', failed).once('end', () => done({
          status: answer.statusCode ?? 0, text,
          get json() { return JSON.parse(text); },
        }));
      });
      asked.once('timeout', () => asked.destroy(new Error(`${method} ${path}: no answer`))).once('error', failed).end(sent);
    });
  }

  get(path: string): Promise<Reply> { return this.ask('GET', path); }

  /** A request the test depends on: anything but 200 stops it. */
  async must(method: string, path: string, body?: Json): Promise<Json> {
    const reply = await this.ask(method, path, body);
    if (reply.status !== 200) throw new Error(`${method} ${path}: ${reply.status} ${reply.text.slice(0, 500)}`);
    return reply.json;
  }

  post(path: string, body: Json = {}): Promise<Json> { return this.must('POST', path, body); }
  put(path: string, body: Json): Promise<Json> { return this.must('PUT', path, body); }

  /** Sign the browser in as this person. */
  async lend(browser: Browser): Promise<void> {
    await browser.setCookies([...this.cookies].map(([name, value]) => ({ name, value, url: this.url })));
  }
}

export class Live {
  home = '';
  viewerUrl = '';
  adminUrl = '';
  private child: ChildProcess | undefined;
  private readonly people = new Map<string, Client>();
  private readonly atExit = () => { this.child?.kill('SIGKILL'); };

  constructor(private readonly given: Config | (() => Config)) {}

  get configPath(): string { return join(this.home, 'config.json'); }
  /** What the server has saved. */
  config(): Config { return JSON.parse(readFileSync(this.configPath, 'utf8')); }
  configure(change: Config): void { writeFileSync(this.configPath, JSON.stringify({ ...this.config(), ...change })); }

  async start(): Promise<void> {
    this.home = mkdtempSync(join(tmpdir(), 'relay-e2e-'));
    const [port, adminPort] = [await freePort(), await freePort()];
    this.viewerUrl = `http://127.0.0.1:${port}`;
    this.adminUrl = `https://127.0.0.1:${adminPort}`;
    const config: Config = {
      host: '127.0.0.1', admin_host: '127.0.0.1', port, admin_port: adminPort, security: ROOMY,
      ...(typeof this.given === 'function' ? this.given() : this.given),
    };
    for (const [module, setting] of Object.entries(LISTENERS)) config[module] = { [setting]: await freePort(), ...config[module] };
    writeFileSync(this.configPath, JSON.stringify(config));
    process.on('exit', this.atExit);
    await this.run();
    await this.client().ask('POST', '/admin/setup', { username: 'owner', name: 'Owner', password: PASSWORD, confirm: PASSWORD }, true);
  }

  /** Start the server, the first time or after `halt`. */
  async run(): Promise<void> {
    const { RELAY_DB_BACKUPS: _backups, ...env } = process.env;
    const log = openSync(join(this.home, 'server.log'), 'a');
    this.child = spawn(BINARY, [], {
      cwd: ROOT, stdio: ['ignore', log, log],
      env: {
        ...env, RELAY_HOME: this.home, RELAY_CONFIG: this.configPath, RELAY_ANNOUNCE: '0', RELAY_KEY_STORE: 'file',
        // No media server: several Relays run at once here, and LiveKit's ports are fixed.
        RELAY_LIVEKIT: devNull, RELAY_LIVEKIT_NO_DOWNLOAD: '1',
      },
    });
    closeSync(log);
    const until = Date.now() + 60_000; // it builds the database and mints the certificate
    while (!(await this.up())) {
      if (Date.now() > until || this.child.exitCode !== null) {
        throw new Error(`relay-server did not start:\n${readFileSync(join(this.home, 'server.log'), 'utf8').slice(-4000)}`);
      }
      await pause(50);
    }
  }

  private async up(): Promise<boolean> {
    try {
      // The panel's port opens on its own: a slow runner answers on the viewer port before it.
      return existsSync(join(this.home, 'certs/admin.crt')) && (await this.viewer().get('/healthz')).status === 200
        && (await this.client().get('/healthz')).status === 200;
    } catch {
      return false;
    }
  }

  /** Stop the server and keep its home. */
  async halt(): Promise<void> {
    const child = this.child;
    if (child === undefined || child.exitCode !== null || child.signalCode !== null) return;
    const gone = new Promise((done) => child.once('exit', done));
    child.kill();
    const late = setTimeout(() => child.kill('SIGKILL'), 15_000);
    await gone;
    clearTimeout(late);
  }

  async stop(): Promise<void> {
    await this.halt();
    process.off('exit', this.atExit);
    if (this.home) rmSync(this.home, { recursive: true, force: true, maxRetries: 5 });
  }

  /** The operator panel, signed out. It trusts the panel's own certificate and nothing else. */
  client(): Client { return new Client(this.adminUrl, readFileSync(join(this.home, 'certs/admin.crt'))); }
  /** The plain viewer port, where a TV or a phone reads. */
  viewer(): Client { return new Client(this.viewerUrl); }
  owner(): Promise<Client> { return this.user('owner'); }

  /** Someone with this role, made the first time and named after it. */
  async user(role: Role): Promise<Client> {
    const known = this.people.get(role);
    if (known) return known;
    if (role !== 'owner') {
      await (await this.owner()).post('/api/admin/users', { username: role, name: role, role, password: TEMPORARY });
      // A new account has a temporary password it must change.
      await (await this.signIn(role, TEMPORARY)).post('/api/admin/me/password', { current: TEMPORARY, new: PASSWORD });
    }
    const person = await this.signIn(role, PASSWORD);
    this.people.set(role, person);
    return person;
  }

  private async signIn(username: string, password: string): Promise<Client> {
    const person = this.client();
    const reply = await person.ask('POST', '/admin/login', { username, password }, true);
    if (reply.status !== 303) throw new Error(`sign-in as ${username} failed: ${reply.status} ${reply.text.slice(0, 200)}`);
    return person;
  }
}

/** A Relay for the tests of the group (or file) this is called in. */
export function relay(config: Config | (() => Config) = {}): Live {
  const live = new Live(config);
  beforeAll(() => live.start());
  afterAll(() => live.stop());
  return live;
}
