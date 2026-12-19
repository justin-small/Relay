import * as Crypto from "expo-crypto";
import * as SecureStore from "expo-secure-store";
import { Platform } from "react-native";

// Relay knows a phone by its user agent: the phones list shows it, and forgetting it there ends every session
// with the same one. So each install has its own.

const KEY = "relay.crew.install.v1";
let known: Promise<string> | null = null;

async function make(): Promise<string> {
  let id = await SecureStore.getItemAsync(KEY);
  if (!id) {
    id = Crypto.randomUUID();
    await SecureStore.setItemAsync(KEY, id, { keychainAccessible: SecureStore.AFTER_FIRST_UNLOCK_THIS_DEVICE_ONLY });
  }
  const kind = Platform.OS === "ios" ? (Platform.isPad ? "iPad" : "iPhone") : "Android";
  return `RelayCrew/1.0 (${kind}; ${id})`;
}

export function userAgent(): Promise<string> {
  known ??= make().catch((error: unknown) => {
    known = null;
    throw error;
  });
  return known;
}
