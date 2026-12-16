export function clock(ts: number | null | undefined, zone?: string | null) {
  if (!ts) return "";
  const options = { hour: "numeric", minute: "2-digit" } as const;
  try {
    return new Date(ts * 1000).toLocaleTimeString([], {
      ...options,
      timeZone: zone ?? undefined,
    });
  } catch {
    return new Date(ts * 1000).toLocaleTimeString([], options);
  }
}

/** Planning Center gives a service time as "1715": shown the way this phone writes times. */
export function serviceTime(text: string | null | undefined) {
  const match = /^(\d{1,2}):?(\d{2})$/.exec(text ?? "");
  if (!match) return text ?? "";
  const date = new Date();
  date.setHours(Number(match[1]), Number(match[2]), 0, 0);
  return date.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
}

export function initials(name: string) {
  return name
    .split(/\s+/)
    .map((part) => part.charAt(0))
    .join("")
    .slice(0, 2)
    .toUpperCase();
}
