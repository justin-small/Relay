import { File, Paths } from "expo-file-system";
import * as SecureStore from "expo-secure-store";
import PinnedHttp, { type PinnedRequest, type PinnedResponse } from "../../modules/relay-pinned-http";
import { userAgent } from "./agent";
import { demoAnswer, demoFile, resetDemo } from "./demo";
import { keepItem, rekeep } from "./keychain";
import type { Server } from "./pairing";

export type Session = Server & { cookie: string; demo?: boolean; away?: boolean };

/** Signed in to nothing: the sample data in `demo.ts` answers instead of a Relay. */
export async function startDemo(): Promise<Session> {
  const session = { origin: "https://demo.invalid", fingerprint: "demo", cookie: "demo", demo: true };
  resetDemo();
  await keepItem(SESSION_KEY, JSON.stringify(session));
  return session;
}

function pretend<T>(path: string, method: string, body?: unknown): T {
  const answered = demoAnswer(path, method, body);
  return answer<T>({ status: answered.status, body: JSON.stringify(answered.body) });
}

export type Me = {
  id: number;
  username: string;
  name: string;
  role: string;
  must_change_password: boolean;
  permissions?: string[];
  /** The church's buildings, each with this person's role there; empty while there is only one. */
  buildings?: Building[];
};

export type Building = { ref: string; name: string; role: string };

const SESSION_KEY = "relay.crew.session.v1";

export async function loadSession(): Promise<Session | null> {
  const stored = await SecureStore.getItemAsync(SESSION_KEY);
  if (!stored) return null;
  try {
    const s = JSON.parse(stored) as Partial<Session>;
    return s.origin && s.fingerprint && s.cookie ? (s as Session) : null;
  } catch {
    return null;
  }
}

export function rekeepSession(): Promise<void> {
  return rekeep(SESSION_KEY);
}

export function forgetSession(): Promise<void> {
  return SecureStore.deleteItemAsync(SESSION_KEY);
}

/** An answer Relay refused, with the sentence it gave. */
export class RelayError extends Error {
  // Not a constructor shorthand: tests/js runs this file with Node, which only strips types.
  readonly status: number;

  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

export function certificateChanged(error: unknown): boolean {
  return (error as { code?: string })?.code === "ERR_CERT_CHANGED";
}

/** A sentence safe to show for anything that can go wrong on the way to Relay. */
export function explain(error: unknown): string {
  if (certificateChanged(error))
    return "Relay's certificate has changed. Sign out and scan the code again.";
  if (error instanceof RelayError) return error.message;
  return "Relay could not be reached. Check that this device is on the church Wi-Fi.";
}

/** Given instead of a fingerprint for the outside address, whose certificate the system checks. */
const SYSTEM_TRUST = "system";
const PROBE_MS = 60_000;
let probed = 0;

/** What the church network's certificate is checked against. */
function pinOf(server: Server): string {
  return server.key ? `${server.fingerprint},${server.key}` : server.fingerprint;
}

/** Where Relay is right now: at the church, pinned to its certificate, or at its outside address. */
export function at(session: Session): { origin: string; fingerprint: string } {
  return session.away && session.remote
    ? { origin: session.remote, fingerprint: SYSTEM_TRUST }
    : { origin: session.origin, fingerprint: pinOf(session) };
}

/** Which certificate check a full address on this session's Relay needs. */
export function trustFor(session: Session, url: string): string {
  const outside = session.remote?.replace(/\/remote-app$/, "");
  return outside && url.startsWith(`${outside}/`) ? SYSTEM_TRUST : pinOf(session);
}

/** `"mismatch"`: something answered there with a certificate that is not this Relay's. */
async function answersAt(session: Session, origin: string, fingerprint: string): Promise<boolean | "mismatch"> {
  try {
    const answered = await request({ url: `${origin}/api/admin/me`, fingerprint, headers: { Cookie: session.cookie } });
    return answered.status === 200;
  } catch (error) {
    return certificateChanged(error) ? "mismatch" : false;
  }
}

async function reaches(session: Session, origin: string, fingerprint: string): Promise<boolean> {
  return (await answersAt(session, origin, fingerprint)) === true;
}

/** While away, looks now and then whether the phone is back on the church's network. */
function lookHome(session: Session) {
  if (!session.away || Date.now() - probed < PROBE_MS) return;
  probed = Date.now();
  void reaches(session, session.origin, pinOf(session)).then((home) => {
    if (home) session.away = false;
  });
}

/** Asks Relay for its outside address and keeps it. An operator switching it off takes it away here. */
export async function learnOutside(session: Session): Promise<void> {
  if (session.demo) return;
  try {
    const { url, key } = await call<{ url: string; key?: string }>(session, "/api/admin/me/outside");
    // Heard over the pinned connection, or the outside one the system vouches for.
    const learnt = !!key && /^[0-9a-f]{64}$/.test(key) && key !== session.key;
    if (learnt) session.key = key;
    // Only an HTTPS address is ever trusted with the session.
    const next = url.startsWith("https://") ? url : undefined;
    // An empty answer from outside cannot take away the way the answer came.
    const moved = next !== session.remote && !(!next && session.away);
    if (moved) session.remote = next;
    if (moved || learnt) await keepSession(session);
  } catch {
    // An older Relay, or none in reach: what was known stays.
  }
}

/** One JSON call with the session's cookie, on a connection Relay's certificate (or the system) vouches for. */
export async function call<T>(
  session: Session,
  path: string,
  method: "GET" | "POST" | "PUT" | "DELETE" = "GET",
  body?: unknown,
): Promise<T> {
  if (session.demo) return pretend<T>(path, method, body);
  lookHome(session);
  const send = async () =>
    request({
      url: at(session).origin + path,
      method,
      fingerprint: at(session).fingerprint,
      headers: {
        Cookie: session.cookie,
        Accept: "application/json",
        ...(body === undefined ? {} : { "Content-Type": "application/json" }),
      },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  // With the tunnel down it is Cloudflare that answers: that is Relay out of reach, not Relay refusing.
  const heard = async () => {
    const reply = await send();
    if (session.away && fromTheGateway(reply.status)) throw Object.assign(new Error("gateway"), { code: "ERR_NETWORK" });
    return reply;
  };
  try {
    return answer<T>(await heard(), path);
  } catch (error) {
    // A certificate that does not match is something else at Relay's address, so Relay is looked for too. Nothing was
    // sent over it, so even a change is safe to send again.
    const wrong = certificateChanged(error);
    if (!wrong && (error as { code?: string })?.code !== "ERR_NETWORK") throw error;
    if (!(await elsewhere(session))) throw error;
    // Only a read is tried again otherwise: a change may have reached Relay before the line dropped.
    if (!wrong && method !== "GET") throw error;
    return answer<T>(await heard(), path);
  }
}

/** A status Cloudflare gives when it cannot reach the tunnel. Relay's own 503 is left alone. */
function fromTheGateway(status: number): boolean {
  return status === 502 || status === 504 || (status >= 520 && status <= 530);
}

/** Every request says which phone it is from. */
async function request(options: PinnedRequest): Promise<PinnedResponse> {
  return PinnedHttp.request({ ...options, headers: { ...options.headers, "User-Agent": await userAgent() } });
}

/**
 * Relay did not answer: finds where it does. Its `.local` name with the same certificate comes first and becomes the
 * address, the old one the fallback; then the outside address. A failure away from the church tries home again. When
 * nothing answers but the `.local` name shows another certificate, that is thrown, so the person is told to scan again.
 */
async function elsewhere(session: Session): Promise<boolean> {
  if (session.away) {
    if (!(await reaches(session, session.origin, pinOf(session)))) return false;
    session.away = false;
    return true;
  }
  const other = session.alt;
  const there = other ? await answersAt(session, other, pinOf(session)) : false;
  if (other && there === true) {
    if (session.alt !== other) return true; // another call got there first
    // Changed in place: the store knows this session by identity.
    session.alt = session.origin;
    session.origin = other;
    await keepSession(session);
    return true;
  }
  if (session.remote && (await reaches(session, session.remote, SYSTEM_TRUST))) {
    session.away = true;
    probed = Date.now();
    return true;
  }
  if (there === "mismatch") throw Object.assign(new Error("certificate"), { code: "ERR_CERT_CHANGED" });
  return false;
}

function keepSession(session: Session): Promise<void> {
  return keepItem(SESSION_KEY, JSON.stringify(session));
}

function answer<T>(response: { status: number; body: string }, path = ""): T {
  let data: unknown = null;
  try {
    data = JSON.parse(response.body);
  } catch {
    // Not JSON: a page, such as the confirm page.
  }
  if (response.status >= 300) {
    const said = data as { detail?: unknown; error?: unknown } | null;
    const detail = said?.detail ?? said?.error;
    // A crew path that is not there means the module is switched off, not that the network or account is wrong.
    if (response.status === 404 && detail === "Not found" && path.startsWith("/crew/")) {
      throw new RelayError(404, "This Relay's crew app is switched off. Ask your Relay administrator.");
    }
    throw new RelayError(
      response.status,
      typeof detail === "string" ? detail : "Relay did not accept that.",
    );
  }
  return data as T;
}

/** Sends a file on this phone as the request body. */
export async function upload<T>(
  session: Session,
  path: string,
  fileUri: string,
): Promise<T> {
  if (session.demo) return pretend<T>(path, "POST");
  return answer<T>(
    await PinnedHttp.upload(
      {
        url: at(session).origin + path,
        method: "POST",
        fingerprint: at(session).fingerprint,
        headers: {
          Cookie: session.cookie,
          "Content-Type": "application/octet-stream",
          "User-Agent": await userAgent(),
        },
      },
      fileUri,
    ),
  );
}

/** Who is signed in, with what they may do. */
export async function whoAmI(session: Session): Promise<Me> {
  const { user, permissions, buildings } = await call<{
    user: Me;
    permissions?: string[];
    buildings?: Building[];
  }>(session, "/api/admin/me");
  return { ...user, permissions: permissions ?? [], buildings: buildings ?? [] };
}

/** Relay gave this account a password that must be replaced before anything else. */
export class MustChangePassword extends RelayError {
  constructor() {
    super(403, "Choose your own password to finish signing in.");
  }
}

export async function changePassword(
  session: Session,
  current: string,
  next: string,
): Promise<void> {
  await call(session, "/api/admin/me/password", "POST", { current, new: next });
}

/** Signs in with a Relay account and keeps the session in the phone's keychain. */
export async function signIn(
  server: Server,
  username: string,
  password: string,
  newPassword?: string,
): Promise<{ session: Session; me: Me }> {
  const response = await request({
    url: `${server.origin}/admin/login`,
    method: "POST",
    fingerprint: pinOf(server),
    headers: { "Content-Type": "application/x-www-form-urlencoded" },
    body: `username=${encodeURIComponent(username)}&password=${encodeURIComponent(password)}`,
  });
  const token = /relay_admin=([^;,\s]+)/.exec(
    response.headers["set-cookie"] ?? "",
  )?.[1];
  if (response.status !== 303 || !token) {
    throw new RelayError(
      response.status,
      response.status === 429
        ? "Too many tries. Wait a few minutes, then try again."
        : response.status === 421
          ? "Relay does not answer to that address. Scan the invite code instead."
          : response.status === 401 || response.status === 303
            ? "That username or password did not work."
            : "Relay could not sign you in. Try again in a moment.",
    );
  }
  const session = { ...server, cookie: `relay_admin=${token}` };
  let user = await whoAmI(session);
  if (user.must_change_password) {
    if (!newPassword) throw new MustChangePassword();
    await changePassword(session, password, newPassword);
    user = await whoAmI(session);
  }
  await keepSession(session);
  await learnOutside(session);
  return { session, me: user };
}

export async function signOut(session: Session): Promise<void> {
  if (session.demo) {
    resetDemo();
    return forgetSession();
  }
  try {
    await request({
      url: `${at(session).origin}/admin/logout`,
      method: "POST",
      fingerprint: at(session).fingerprint,
      headers: { Cookie: session.cookie },
    });
  } finally {
    await forgetSession();
  }
}

/** Fetches a crew file over the pinned connection and returns where it was put. */
export async function download(
  session: Session,
  path: string,
  fileName: string,
): Promise<string> {
  if (session.demo) {
    const file = new File(Paths.cache, fileName);
    file.create({ overwrite: true });
    file.write(demoFile(path));
    return Promise.resolve(file.uri);
  }
  return PinnedHttp.download(
    {
      url: at(session).origin + path,
      fingerprint: at(session).fingerprint,
      headers: { Cookie: session.cookie, "User-Agent": await userAgent() },
    },
    fileName,
  );
}

export function readFingerprint(origin: string): Promise<string> {
  return PinnedHttp.fingerprint(origin);
}
