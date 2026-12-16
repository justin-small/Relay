import { File, Paths } from "expo-file-system";
import * as SecureStore from "expo-secure-store";
import PinnedHttp from "../../modules/relay-pinned-http";
import { demoAnswer, demoFile, resetDemo } from "./demo";
import type { Server } from "./pairing";

export type Session = Server & { cookie: string; demo?: boolean };

/** Signed in to nothing: the sample data in `demo.ts` answers instead of a Relay. */
export async function startDemo(): Promise<Session> {
  const session = { origin: "https://demo.invalid", fingerprint: "demo", cookie: "demo", demo: true };
  resetDemo();
  await SecureStore.setItemAsync(SESSION_KEY, JSON.stringify(session));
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
};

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

export function forgetSession(): Promise<void> {
  return SecureStore.deleteItemAsync(SESSION_KEY);
}

/** An answer Relay refused, with the sentence it gave. */
export class RelayError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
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

/** One JSON call with the session's cookie, on a connection pinned to Relay's certificate. */
export async function call<T>(
  session: Session,
  path: string,
  method: "GET" | "POST" | "PUT" | "DELETE" = "GET",
  body?: unknown,
): Promise<T> {
  if (session.demo) return pretend<T>(path, method, body);
  const response = await PinnedHttp.request({
    url: session.origin + path,
    method,
    fingerprint: session.fingerprint,
    headers: {
      Cookie: session.cookie,
      Accept: "application/json",
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  return answer<T>(response);
}

function answer<T>(response: { status: number; body: string }): T {
  let data: unknown = null;
  try {
    data = JSON.parse(response.body);
  } catch {
    // Not JSON: a page, such as the confirm page.
  }
  if (response.status >= 300) {
    const detail = (data as { detail?: unknown } | null)?.detail;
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
        url: session.origin + path,
        method: "POST",
        fingerprint: session.fingerprint,
        headers: {
          Cookie: session.cookie,
          "Content-Type": "application/octet-stream",
        },
      },
      fileUri,
    ),
  );
}

/** Who is signed in, with what they may do. */
export async function whoAmI(session: Session): Promise<Me> {
  const { user, permissions } = await call<{
    user: Me;
    permissions?: string[];
  }>(session, "/api/admin/me");
  return { ...user, permissions: permissions ?? [] };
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
  const response = await PinnedHttp.request({
    url: `${server.origin}/admin/login`,
    method: "POST",
    fingerprint: server.fingerprint,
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
  await SecureStore.setItemAsync(SESSION_KEY, JSON.stringify(session), {
    keychainAccessible: SecureStore.WHEN_UNLOCKED_THIS_DEVICE_ONLY,
  });
  return { session, me: user };
}

export async function signOut(session: Session): Promise<void> {
  if (session.demo) {
    resetDemo();
    return forgetSession();
  }
  try {
    await PinnedHttp.request({
      url: `${session.origin}/admin/logout`,
      method: "POST",
      fingerprint: session.fingerprint,
      headers: { Cookie: session.cookie },
    });
  } finally {
    await forgetSession();
  }
}

/** Fetches a crew file over the pinned connection and returns where it was put. */
export function download(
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
      url: session.origin + path,
      fingerprint: session.fingerprint,
      headers: { Cookie: session.cookie },
    },
    fileName,
  );
}

export function readFingerprint(origin: string): Promise<string> {
  return PinnedHttp.fingerprint(origin);
}
