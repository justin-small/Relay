import * as SecureStore from "expo-secure-store";
import { keepItem, rekeep } from "./keychain";

/** Choices that belong to this phone, not to the account. */
/** `buttons` (Android): talk with a headset or push-to-talk button. */
export type Prefs = { lock: boolean; awake: boolean; reminders: boolean; pages: boolean; buttons: boolean };

const KEY = "relay.crew.prefs.v1";
export const defaults: Prefs = { lock: false, awake: false, reminders: false, pages: true, buttons: false };

export async function loadPrefs(): Promise<Prefs> {
  try {
    const kept = JSON.parse((await SecureStore.getItemAsync(KEY)) ?? "{}") as Partial<Prefs>;
    return {
      lock: kept.lock === true,
      awake: kept.awake === true,
      reminders: kept.reminders === true,
      pages: kept.pages !== false,
      buttons: kept.buttons === true,
    };
  } catch {
    return defaults;
  }
}

export function savePrefs(prefs: Prefs): Promise<void> {
  return keepItem(KEY, JSON.stringify(prefs));
}

export function rekeepPrefs(): Promise<void> {
  return rekeep(KEY);
}
