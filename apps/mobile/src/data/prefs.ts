import * as SecureStore from "expo-secure-store";

/** Choices that belong to this phone, not to the account. */
export type Prefs = { lock: boolean; awake: boolean; reminders: boolean; pages: boolean };

const KEY = "relay.crew.prefs.v1";
export const defaults: Prefs = { lock: false, awake: false, reminders: false, pages: true };

export async function loadPrefs(): Promise<Prefs> {
  try {
    const kept = JSON.parse((await SecureStore.getItemAsync(KEY)) ?? "{}") as Partial<Prefs>;
    return {
      lock: kept.lock === true,
      awake: kept.awake === true,
      reminders: kept.reminders === true,
      pages: kept.pages !== false,
    };
  } catch {
    return defaults;
  }
}

export function savePrefs(prefs: Prefs): Promise<void> {
  return SecureStore.setItemAsync(KEY, JSON.stringify(prefs));
}
