/**
 * Which Relay this phone talks to: its address and the one certificate it trusts there. `alt` is Relay's own
 * `.local` name, tried when the address has changed.
 */
/** `remote` is Relay's address from outside the building, when the operator allows this account to use it. */
/** `key` is the SHA-256 of Relay's public key, learnt once signed in: it survives a replaced certificate. */
export type Server = { origin: string; fingerprint: string; key?: string; alt?: string; remote?: string };

const ORIGIN = /^https:\/\/(\[[0-9a-f:.]+\]|[a-z0-9.-]+)(:\d{1,5})?$/i;

/** Reads the code on Relay's "Invite the crew": `relaycrew://pair?url=https://host:port&fp=<sha256>[&alt=…]`. */
export function parsePairing(text: string): Server | null {
  const match = /^relaycrew:\/\/pair\?url=([^&]+)&fp=([0-9a-f]{64})(?:&alt=([^&]+))?$/i.exec(text.trim());
  if (!match) return null;
  const origin = parseOrigin(match[1] ?? "");
  if (!origin) return null;
  const alt = match[3] ? parseOrigin(match[3]) : null;
  return { origin, fingerprint: (match[2] ?? "").toLowerCase(), ...(alt && alt !== origin ? { alt } : {}) };
}

/** A typed address: `https://` is assumed, a path is dropped. */
export function parseOrigin(text: string): string | null {
  const trimmed = text.trim().replace(/^https:\/\//i, "").split("/")[0] ?? "";
  const origin = `https://${trimmed}`;
  return ORIGIN.test(origin) ? origin : null;
}

export function spacedFingerprint(fingerprint: string): string {
  return fingerprint.replace(/(.{4})(?=.)/g, "$1 ");
}
