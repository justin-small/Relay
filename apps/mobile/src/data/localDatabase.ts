import { isSQLCipher, open, type DB, type Scalar } from "@op-engineering/op-sqlite";
import * as Crypto from "expo-crypto";
import * as SecureStore from "expo-secure-store";

const DATABASE_NAME = "relay-crew.sqlite";
const DATABASE_KEY_NAME = "relay.crew.database-key.v1";
const KEYCHAIN_SERVICE = "com.relay.crew.database";
const DATABASE_VERSION = 2;
const MESSAGE_RETENTION_DAYS = 30;

let databaseTask: Promise<DB> | undefined;

/** Opens the encrypted cache once per app runtime and applies its schema migrations. */
export function openLocalDatabase(): Promise<DB> {
  if (databaseTask) return databaseTask;

  databaseTask = initializeDatabase().catch((error: unknown) => {
    databaseTask = undefined;
    throw error;
  });
  return databaseTask;
}

async function initializeDatabase(): Promise<DB> {
  if (!isSQLCipher()) {
    throw new Error("Encrypted local storage is unavailable in this app build.");
  }

  const encryptionKey = await getOrCreateDatabaseKey();
  const database = open({ name: DATABASE_NAME, encryptionKey });

  try {
    await database.execute("PRAGMA foreign_keys = ON");
    await database.execute("PRAGMA journal_mode = WAL");

    const versionResult = await database.execute("PRAGMA user_version");
    const versionRow = versionResult.rows[0] as
      | { user_version?: number }
      | undefined;
    const version = Number(versionRow?.user_version ?? 0);

    let currentVersion = version;
    if (currentVersion === 0) {
      await applyInitialSchema(database);
      currentVersion = 1;
    }
    if (currentVersion === 1) {
      await applySearchMigration(database);
      currentVersion = 2;
    }
    if (currentVersion !== DATABASE_VERSION) {
      throw new Error("The local database version is not supported.");
    }

    const retentionStart = new Date(
      Date.now() - MESSAGE_RETENTION_DAYS * 24 * 60 * 60 * 1000,
    ).toISOString();
    await database.execute("DELETE FROM messages WHERE created_at < ?", [
      retentionStart,
    ]);
    return database;
  } catch (error) {
    database.close();
    throw error;
  }
}

async function getOrCreateDatabaseKey(): Promise<string> {
  const existingKey = await SecureStore.getItemAsync(DATABASE_KEY_NAME, {
    keychainService: KEYCHAIN_SERVICE,
  });
  if (existingKey && /^[0-9a-f]{64}$/i.test(existingKey)) return existingKey;
  if (existingKey) throw new Error("The local database key is invalid.");

  const bytes = await Crypto.getRandomBytesAsync(32);
  const newKey = Array.from(bytes, (byte) =>
    byte.toString(16).padStart(2, "0"),
  ).join("");
  await SecureStore.setItemAsync(DATABASE_KEY_NAME, newKey, {
    keychainService: KEYCHAIN_SERVICE,
    keychainAccessible: SecureStore.WHEN_UNLOCKED_THIS_DEVICE_ONLY,
  });
  return newKey;
}

async function applyInitialSchema(database: DB): Promise<void> {
  await database.executeBatch([
    [
      "CREATE TABLE churches (id TEXT PRIMARY KEY, display_name TEXT NOT NULL, server_origin TEXT NOT NULL, created_at TEXT NOT NULL)",
    ],
    [
      "CREATE TABLE channels (church_id TEXT NOT NULL REFERENCES churches(id) ON DELETE CASCADE, id TEXT NOT NULL, name TEXT NOT NULL, updated_at TEXT NOT NULL, PRIMARY KEY (church_id, id))",
    ],
    [
      "CREATE TABLE messages (church_id TEXT NOT NULL REFERENCES churches(id) ON DELETE CASCADE, id TEXT NOT NULL, client_id TEXT, channel_id TEXT NOT NULL, author_id TEXT, author_name TEXT NOT NULL, body TEXT NOT NULL, created_at TEXT NOT NULL, delivery_state TEXT NOT NULL, PRIMARY KEY (church_id, id), UNIQUE (church_id, client_id))",
    ],
    [
      "CREATE INDEX messages_by_channel_time ON messages (church_id, channel_id, created_at)",
    ],
    [
      "CREATE VIRTUAL TABLE message_search USING fts5(church_id UNINDEXED, message_id UNINDEXED, body)",
    ],
    [
      "CREATE TABLE outbox (client_id TEXT PRIMARY KEY, church_id TEXT NOT NULL REFERENCES churches(id) ON DELETE CASCADE, operation TEXT NOT NULL, payload_json TEXT NOT NULL, created_at TEXT NOT NULL, attempts INTEGER NOT NULL DEFAULT 0)",
    ],
    ["CREATE INDEX outbox_by_church_time ON outbox (church_id, created_at)"],
    [
      "CREATE TABLE checklist_items (church_id TEXT NOT NULL REFERENCES churches(id) ON DELETE CASCADE, id TEXT NOT NULL, title TEXT NOT NULL, completed INTEGER NOT NULL DEFAULT 0, updated_at TEXT NOT NULL, PRIMARY KEY (church_id, id))",
    ],
    [
      "CREATE TABLE attachment_cache (church_id TEXT NOT NULL REFERENCES churches(id) ON DELETE CASCADE, id TEXT NOT NULL, message_id TEXT, local_uri TEXT NOT NULL, mime_type TEXT, byte_size INTEGER, cached_at TEXT NOT NULL, PRIMARY KEY (church_id, id))",
    ],
    [
      "CREATE TABLE sync_cursors (church_id TEXT NOT NULL REFERENCES churches(id) ON DELETE CASCADE, stream TEXT NOT NULL, cursor TEXT, updated_at TEXT NOT NULL, PRIMARY KEY (church_id, stream))",
    ],
    [
      "CREATE TABLE device_preferences (church_id TEXT NOT NULL REFERENCES churches(id) ON DELETE CASCADE, preference TEXT NOT NULL, value_json TEXT NOT NULL, updated_at TEXT NOT NULL, PRIMARY KEY (church_id, preference))",
    ],
    ["PRAGMA user_version = 1"],
  ]);
}

async function applySearchMigration(database: DB): Promise<void> {
  await database.executeBatch([
    ["DELETE FROM message_search"],
    [
      "INSERT INTO message_search (church_id, message_id, body) SELECT church_id, id, body FROM messages",
    ],
    [
      "CREATE TRIGGER IF NOT EXISTS message_search_insert AFTER INSERT ON messages BEGIN INSERT INTO message_search (church_id, message_id, body) VALUES (NEW.church_id, NEW.id, NEW.body); END",
    ],
    [
      "CREATE TRIGGER IF NOT EXISTS message_search_update AFTER UPDATE ON messages BEGIN DELETE FROM message_search WHERE church_id = OLD.church_id AND message_id = OLD.id; INSERT INTO message_search (church_id, message_id, body) VALUES (NEW.church_id, NEW.id, NEW.body); END",
    ],
    [
      "CREATE TRIGGER IF NOT EXISTS message_search_delete AFTER DELETE ON messages BEGIN DELETE FROM message_search WHERE church_id = OLD.church_id AND message_id = OLD.id; END",
    ],
    ["PRAGMA user_version = 2"],
  ]);
}

export type LocalChurch = {
  id: string;
  displayName: string;
  serverOrigin: string;
  createdAt: string;
};

export type LocalChannel = {
  id: string;
  name: string;
};

export type SeedMessage = {
  id: string;
  channelId: string;
  authorId: string | null;
  authorName: string;
  body: string;
  createdAt: string;
};

export type CachedMessage = {
  id: string;
  channel: string;
  author: string;
  time: string;
  text: string;
  mine: boolean;
  deliveryState: "accepted" | "pending";
};

export async function seedChurchCache(
  church: LocalChurch,
  channels: LocalChannel[],
  messages: SeedMessage[],
  checklist: { id: string; title: string; completed: boolean }[],
): Promise<void> {
  const database = await openLocalDatabase();
  const commands: [string, Scalar[]][] = [
    [
      "INSERT INTO churches (id, display_name, server_origin, created_at) VALUES (?, ?, ?, ?) ON CONFLICT(id) DO UPDATE SET display_name = excluded.display_name, server_origin = excluded.server_origin",
      [church.id, church.displayName, church.serverOrigin, church.createdAt],
    ],
  ];

  for (const channel of channels) {
    commands.push([
      "INSERT OR IGNORE INTO channels (church_id, id, name, updated_at) VALUES (?, ?, ?, ?)",
      [church.id, channel.id, channel.name, church.createdAt],
    ]);
  }
  for (const message of messages) {
    commands.push([
      "INSERT OR IGNORE INTO messages (church_id, id, channel_id, author_id, author_name, body, created_at, delivery_state) VALUES (?, ?, ?, ?, ?, ?, ?, 'accepted')",
      [
        church.id,
        message.id,
        message.channelId,
        message.authorId,
        message.authorName,
        message.body,
        message.createdAt,
      ],
    ]);
  }
  for (const item of checklist) {
    commands.push([
      "INSERT OR IGNORE INTO checklist_items (church_id, id, title, completed, updated_at) VALUES (?, ?, ?, ?, ?)",
      [
        church.id,
        item.id,
        item.title,
        item.completed ? 1 : 0,
        church.createdAt,
      ],
    ]);
  }
  await database.executeBatch(commands);
}

export async function loadCachedMessages(
  churchId: string,
): Promise<CachedMessage[]> {
  const database = await openLocalDatabase();
  const result = await database.execute(
    "SELECT messages.id, channels.name AS channel, messages.author_name AS author, messages.body AS body, messages.created_at AS created_at, messages.author_id AS author_id, messages.delivery_state AS delivery_state FROM messages JOIN channels ON channels.church_id = messages.church_id AND channels.id = messages.channel_id WHERE messages.church_id = ? ORDER BY messages.created_at ASC",
    [churchId],
  );
  const rows = result.rows as unknown as {
    id: string;
    channel: string;
    author: string;
    body: string;
    created_at: string;
    author_id: string | null;
    delivery_state: "accepted" | "pending";
  }[];
  return rows.map((row) => ({
    id: row.id,
    channel: row.channel,
    author: row.author,
    time: new Date(row.created_at).toLocaleTimeString([], {
      hour: "numeric",
      minute: "2-digit",
    }),
    text: row.body,
    mine: row.author_id === "sample-user" || row.author === "You",
    deliveryState: row.delivery_state,
  }));
}

export async function loadChecklistState(
  churchId: string,
): Promise<Record<string, boolean>> {
  const database = await openLocalDatabase();
  const result = await database.execute(
    "SELECT id, completed FROM checklist_items WHERE church_id = ?",
    [churchId],
  );
  const rows = result.rows as unknown as { id: string; completed: number }[];
  return Object.fromEntries(rows.map((row) => [row.id, row.completed === 1]));
}

export type OutgoingMessage = {
  id: string;
  churchId: string;
  channelId: string;
  authorId: string | null;
  authorName: string;
  body: string;
  createdAt: string;
};

/** Persists the local message and its retryable server operation in one transaction. */
export async function queueOutgoingMessage(
  message: OutgoingMessage,
): Promise<void> {
  const database = await openLocalDatabase();
  const payload = JSON.stringify({
    client_message_id: message.id,
    channel_id: message.channelId,
    body: message.body,
  });
  await database.executeBatch([
    [
      "INSERT INTO messages (church_id, id, client_id, channel_id, author_id, author_name, body, created_at, delivery_state) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'pending')",
      [
        message.churchId,
        message.id,
        message.id,
        message.channelId,
        message.authorId,
        message.authorName,
        message.body,
        message.createdAt,
      ],
    ],
    [
      "INSERT INTO outbox (client_id, church_id, operation, payload_json, created_at) VALUES (?, ?, ?, ?, ?)",
      [message.id, message.churchId, "send_message", payload, message.createdAt],
    ],
  ]);
}

export async function markMessageAccepted(
  churchId: string,
  clientMessageId: string,
  serverMessageId: string,
): Promise<void> {
  const database = await openLocalDatabase();
  await database.executeBatch([
    [
      "UPDATE messages SET id = ?, delivery_state = ? WHERE church_id = ? AND client_id = ?",
      [serverMessageId, "accepted", churchId, clientMessageId],
    ],
    [
      "DELETE FROM outbox WHERE church_id = ? AND client_id = ?",
      [churchId, clientMessageId],
    ],
  ]);
}

export async function saveChecklistState(
  churchId: string,
  itemId: string,
  title: string,
  completed: boolean,
): Promise<void> {
  const database = await openLocalDatabase();
  await database.execute(
    "INSERT INTO checklist_items (church_id, id, title, completed, updated_at) VALUES (?, ?, ?, ?, ?) ON CONFLICT(church_id, id) DO UPDATE SET title = excluded.title, completed = excluded.completed, updated_at = excluded.updated_at",
    [churchId, itemId, title, completed ? 1 : 0, new Date().toISOString()],
  );
}
