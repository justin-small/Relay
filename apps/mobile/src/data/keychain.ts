import * as SecureStore from "expo-secure-store";

/**
 * How this app keeps what it needs while the phone is locked (the intercom reconnecting, the background check):
 * readable after the first unlock, and never copied to another device.
 */
export function keepItem(key: string, value: string): Promise<void> {
  return SecureStore.setItemAsync(key, value, { keychainAccessible: SecureStore.AFTER_FIRST_UNLOCK_THIS_DEVICE_ONLY });
}

/** Saves an item again, so one kept by an earlier version (readable only when unlocked) gets the class above. */
export async function rekeep(key: string): Promise<void> {
  const value = await SecureStore.getItemAsync(key);
  if (value !== null) await keepItem(key, value);
}
