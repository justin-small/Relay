/** Which Relay this phone talks to: its address and the one certificate it trusts there. */
export type Server = { origin: string; fingerprint: string };

const ORIGIN = /^https:\/\/(\[[0-9a-f:.]+\]|[a-z0-9.-]+)(:\d{1,5})?$/i;

/** Reads the code on Relay's "Invite the crew": `relaycrew://pair?url=https://host:port&fp=<sha256>`. */
export function parsePairing(text: string): Server | null {
  const match = /^relaycrew:\/\/pair\?url=([^&]+)&fp=([0-9a-f]{64})$/i.exec(
    text.trim(),
  );
  if (!match) return null;
  const origin = parseOrigin(match[1] ?? "");
  return origin ? { origin, fingerprint: (match[2] ?? "").toLowerCase() } : null;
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
