//! Starting a transaction on `relay.db` that will write.

use sqlx::{Sqlite, SqlitePool, Transaction};

/// A transaction that holds the write lock from its start, so it waits its turn (the pool's `busy_timeout`) behind another writer.
///
/// `pool.begin()` takes the lock only at its first write. When it has read something before that and another connection is
/// writing or has written since, SQLite refuses it with "database is locked" at once: waiting could not make what it read true
/// again (#913, #1212). So every transaction that writes starts here, and `tests/test_rust_modules.py` fails on a plain `begin()`.
///
/// Everything until the commit goes through the transaction: another write on the pool meanwhile waits for this one.
pub async fn write(pool: &SqlitePool) -> Result<Transaction<'static, Sqlite>, sqlx::Error> {
    pool.begin_with("BEGIN IMMEDIATE").await
}
