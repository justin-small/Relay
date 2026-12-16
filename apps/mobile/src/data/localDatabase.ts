import { isSQLCipher, open, type DB } from "@op-engineering/op-sqlite";
import * as Crypto from "expo-crypto";
import * as SecureStore from "expo-secure-store";

const DATABASE_NAME = "relay-crew-cache.sqlite";
const DATABASE_KEY_NAME = "relay.crew.database-key.v1";
const KEYCHAIN_SERVICE = "com.relay.crew.database";

let databaseTask: Promise<DB> | undefined;

/** Opens the encrypted cache of Relay's last answers, once per app runtime. */
function openCache(): Promise<DB> {
  databaseTask ??= initialize().catch((error: unknown) => {
    databaseTask = undefined;
    throw error;
  });
  return databaseTask;
}

async function initialize(): Promise<DB> {
  if (!isSQLCipher()) {
    throw new Error("Encrypted local storage is unavailable in this app build.");
  }
  const database = open({
    name: DATABASE_NAME,
    encryptionKey: await databaseKey(),
  });
  await database.execute(
    "CREATE TABLE IF NOT EXISTS answers (name TEXT PRIMARY KEY, value TEXT NOT NULL)",
  );
  return database;
}

async function databaseKey(): Promise<string> {
  const options = { keychainService: KEYCHAIN_SERVICE };
  const existing = await SecureStore.getItemAsync(DATABASE_KEY_NAME, options);
  if (existing && /^[0-9a-f]{64}$/i.test(existing)) return existing;
  if (existing) throw new Error("The local database key is invalid.");
  const bytes = await Crypto.getRandomBytesAsync(32);
  const key = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  await SecureStore.setItemAsync(DATABASE_KEY_NAME, key, {
    ...options,
    keychainAccessible: SecureStore.WHEN_UNLOCKED_THIS_DEVICE_ONLY,
  });
  return key;
}

export async function remember(name: string, value: unknown): Promise<void> {
  const database = await openCache();
  await database.execute(
    "INSERT INTO answers (name, value) VALUES (?, ?) ON CONFLICT(name) DO UPDATE SET value = excluded.value",
    [name, JSON.stringify(value)],
  );
}

export async function recall(): Promise<Record<string, unknown>> {
  const database = await openCache();
  const result = await database.execute("SELECT name, value FROM answers");
  const rows = result.rows as unknown as { name: string; value: string }[];
  return Object.fromEntries(rows.map((r) => [r.name, JSON.parse(r.value)]));
}

export async function forgetAll(): Promise<void> {
  const database = await openCache();
  await database.execute("DELETE FROM answers");
}
