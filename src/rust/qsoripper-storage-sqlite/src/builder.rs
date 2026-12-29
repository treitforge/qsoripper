//! Builder for configuring the `SQLite` storage adapter.

use crate::migrations::{
    HISTORY_INDEX_MIGRATION, INITIAL_SCHEMA, LOTW_SYNC_METADATA_MIGRATION, SOFT_DELETE_MIGRATION,
};
use crate::SqliteStorage;
use qsoripper_core::storage::StorageError;
use sqlite::{Connection, ConnectionThreadSafe, State, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// Configures SQLite-backed storage for the engine.
#[derive(Debug, Clone)]
pub struct SqliteStorageBuilder {
    path: Option<PathBuf>,
    busy_timeout: Duration,
}

impl Default for SqliteStorageBuilder {
    fn default() -> Self {
        Self {
            path: Some(PathBuf::from("qsoripper.db")),
            busy_timeout: Duration::from_secs(5),
        }
    }
}

impl SqliteStorageBuilder {
    /// Create a builder that targets `qsoripper.db` in the current working directory.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Store the database at the provided filesystem path.
    #[must_use]
    pub fn path(mut self, path: impl Into<PathBuf>) -> Self {
        self.path = Some(path.into());
        self
    }

    /// Use an in-memory `SQLite` database.
    #[must_use]
    pub fn in_memory(mut self) -> Self {
        self.path = None;
        self
    }

    /// Override the busy timeout used for `SQLite` write contention.
    #[must_use]
    pub fn busy_timeout(mut self, timeout: Duration) -> Self {
        self.busy_timeout = timeout;
        self
    }

    /// Open the database, apply PRAGMAs, run migrations, and return the storage backend.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] when the database cannot be opened, configured,
    /// or migrated.
    pub fn build(self) -> Result<SqliteStorage, StorageError> {
        let mut connection = match self.path.as_ref() {
            Some(path) => {
                ensure_parent_directory(path)?;
                Connection::open_thread_safe(path).map_err(map_sqlite_error)?
            }
            None => Connection::open_thread_safe(":memory:").map_err(map_sqlite_error)?,
        };

        let timeout_ms = usize::try_from(self.busy_timeout.as_millis()).unwrap_or(usize::MAX);
        connection
            .set_busy_timeout(timeout_ms)
            .map_err(map_sqlite_error)?;
        connection
            .execute("PRAGMA foreign_keys = ON;")
            .map_err(map_sqlite_error)?;
        if self.path.is_some() {
            connection
                .execute("PRAGMA journal_mode = WAL;")
                .map_err(map_sqlite_error)?;
        }
        connection
            .execute(INITIAL_SCHEMA)
            .map_err(map_sqlite_error)?;
        apply_soft_delete_migration(&connection)?;
        apply_import_key_migration(&connection)?;
        apply_activation_migration(&connection)?;
        apply_lotw_sync_metadata_migration(&connection)?;
        connection
            .execute(HISTORY_INDEX_MIGRATION)
            .map_err(map_sqlite_error)?;
        connection.execute("CREATE TABLE IF NOT EXISTS qso_logbook_identity (singleton INTEGER PRIMARY KEY CHECK(singleton=1), logbook_id TEXT NOT NULL); CREATE TABLE IF NOT EXISTS qso_create_operations (operation_id TEXT PRIMARY KEY, request_digest BLOB NOT NULL, local_id TEXT NOT NULL, qrz_sync_state INTEGER NOT NULL, lotw_sync_state INTEGER NOT NULL, qrz_logid TEXT); CREATE INDEX IF NOT EXISTS idx_qso_create_operations_local_id ON qso_create_operations (local_id)").map_err(map_sqlite_error)?;
        connection.execute("CREATE TABLE IF NOT EXISTS qso_upload_claims (local_id TEXT NOT NULL, provider INTEGER NOT NULL, revision TEXT NOT NULL, attempted_qso BLOB NOT NULL, attempted_at_seconds INTEGER NOT NULL, attempted_at_nanos INTEGER NOT NULL, create_operation_id TEXT NULL, PRIMARY KEY(local_id,provider)); CREATE TABLE IF NOT EXISTS qso_upload_reconciliations (revision TEXT NOT NULL, local_id TEXT NOT NULL, provider INTEGER NOT NULL, action INTEGER NOT NULL, qrz_logid TEXT NULL, resolved_at_seconds INTEGER NOT NULL, resolved_at_nanos INTEGER NOT NULL, PRIMARY KEY(revision,provider))").map_err(map_sqlite_error)?;
        connection.execute("CREATE TABLE IF NOT EXISTS qso_qrz_delete_attempts (local_id TEXT PRIMARY KEY NOT NULL, qrz_logid TEXT NOT NULL)").map_err(map_sqlite_error)?;
        connection
            .execute("CREATE INDEX IF NOT EXISTS idx_qsos_qrz_logid ON qsos(qrz_logid)")
            .map_err(map_sqlite_error)?;
        connection.execute("CREATE INDEX IF NOT EXISTS idx_qsos_legacy_qrz_candidates ON qsos(local_id) WHERE (instr(record,X'4150505F51525A4C4F475F4C4F474944')>0 OR instr(record,X'4150505F51525A5F4C4F474944')>0)").map_err(map_sqlite_error)?;
        connection.execute("CREATE INDEX IF NOT EXISTS idx_qsos_qrz_logid_normalized ON qsos (CASE WHEN qrz_logid <> '' AND qrz_logid NOT GLOB '*[^0-9]*' THEN COALESCE(NULLIF(ltrim(qrz_logid,'0'),''),'0') ELSE qrz_logid END)").map_err(map_sqlite_error)?;
        connection
            .execute(
                "UPDATE qso_create_operations SET qrz_logid = NULL WHERE qrz_logid IS NOT NULL",
            )
            .map_err(map_sqlite_error)?;
        let identity = qsoripper_core::domain::qso::new_local_id();
        let mut statement = connection
            .prepare(
                "INSERT OR IGNORE INTO qso_logbook_identity (singleton, logbook_id) VALUES (1, ?)",
            )
            .map_err(map_sqlite_error)?;
        statement
            .bind((1, identity.as_str()))
            .map_err(map_sqlite_error)?;
        statement.next().map_err(map_sqlite_error)?;
        drop(statement);

        let upload_lock_dir = self
            .path
            .as_ref()
            .map(|path| {
                let canonical = std::fs::canonicalize(path)
                    .map_err(|error| StorageError::backend(error.to_string()))?;
                let mut lock_dir = canonical.into_os_string();
                lock_dir.push(".qsoripper-upload-locks");
                Ok::<_, StorageError>(std::path::PathBuf::from(lock_dir))
            })
            .transpose()?;

        Ok(SqliteStorage {
            connection: Mutex::new(connection),
            upload_lock_dir,
            memory_upload_locks: (0..64)
                .map(|_| std::sync::Arc::new(tokio::sync::Mutex::new(())))
                .collect(),
        })
    }
}

fn apply_activation_migration(connection: &ConnectionThreadSafe) -> Result<(), StorageError> {
    crate::with_immediate_transaction(connection, || {
        connection
            .execute(crate::migrations::ACTIVATION_SESSIONS)
            .map_err(map_sqlite_error)?;
        if !has_column(connection, "qsos", "activation_session_id")? {
            connection
                .execute(
                    "ALTER TABLE qsos ADD COLUMN activation_session_id TEXT
                     REFERENCES activation_sessions(session_id)",
                )
                .map_err(map_sqlite_error)?;
        }
        connection
            .execute(
                "CREATE INDEX IF NOT EXISTS idx_qsos_activation
                 ON qsos(activation_session_id, utc_timestamp_ms, local_id)
                 WHERE activation_session_id IS NOT NULL",
            )
            .map_err(map_sqlite_error)
    })
}

fn apply_import_key_migration(connection: &ConnectionThreadSafe) -> Result<(), StorageError> {
    crate::with_immediate_transaction(connection, || {
        if !has_column(connection, "qsos", "external_identity")? {
            connection
                .execute(
                    "ALTER TABLE qsos ADD COLUMN external_identity TEXT;
                 ALTER TABLE qsos ADD COLUMN import_fingerprint TEXT;",
                )
                .map_err(map_sqlite_error)?;
            backfill_import_keys(connection)?;
        }
        connection
            .execute(crate::migrations::IMPORT_KEYS)
            .map_err(map_sqlite_error)
    })
}

fn backfill_import_keys(connection: &ConnectionThreadSafe) -> Result<(), StorageError> {
    // Keep memory bounded and finish each read before changing the same table.
    let mut last = i64::MIN;
    loop {
        let mut batch = Vec::new();
        let mut rows = connection.prepare(
            "SELECT rowid, record FROM qsos WHERE rowid > ? AND instr(record, CAST('APP_' AS BLOB)) > 0 ORDER BY rowid LIMIT 256"
        ).map_err(map_sqlite_error)?;
        rows.bind((1, last)).map_err(map_sqlite_error)?;
        while rows.next().map_err(map_sqlite_error)? == State::Row {
            last = rows.read::<i64, _>(0).map_err(map_sqlite_error)?;
            let bytes = rows.read::<Vec<u8>, _>(1).map_err(map_sqlite_error)?;
            let qso = crate::decode_qso(&bytes)?;
            batch.push([
                crate::external_identity(&qso),
                crate::import_fingerprint(&qso),
                Value::Integer(last),
            ]);
        }
        drop(rows);
        if batch.is_empty() {
            return Ok(());
        }
        for values in batch {
            crate::execute_statement(
                connection,
                "UPDATE qsos SET external_identity = ?, import_fingerprint = ? WHERE rowid = ?",
                &values,
            )
            .map_err(map_sqlite_error)?;
        }
    }
}

fn apply_lotw_sync_metadata_migration(
    connection: &ConnectionThreadSafe,
) -> Result<(), StorageError> {
    let has_last_sync = has_column(connection, "sync_metadata", "lotw_last_sync_ms")?;
    let has_last_qsl = has_column(connection, "sync_metadata", "lotw_last_qsl")?;
    match (has_last_sync, has_last_qsl) {
        (true, true) => return Ok(()),
        (false, false) => connection.execute(LOTW_SYNC_METADATA_MIGRATION),
        (false, true) => {
            connection.execute("ALTER TABLE sync_metadata ADD COLUMN lotw_last_sync_ms INTEGER;")
        }
        (true, false) => {
            connection.execute("ALTER TABLE sync_metadata ADD COLUMN lotw_last_qsl TEXT;")
        }
    }
    .map_err(map_sqlite_error)?;
    Ok(())
}

/// Apply the soft-delete migration only when the columns are missing.
/// `SQLite` has no `ALTER TABLE ADD COLUMN IF NOT EXISTS`, so we probe
/// `pragma_table_info` first and skip the migration on databases that
/// already carry the columns.
fn apply_soft_delete_migration(connection: &ConnectionThreadSafe) -> Result<(), StorageError> {
    if has_column(connection, "qsos", "deleted_at_ms")?
        && has_column(connection, "qsos", "pending_remote_delete")?
    {
        // Index creation is `IF NOT EXISTS` already and cheap, but skipping
        // the entire script avoids the `ALTER TABLE` failure path.
        connection
            .execute("CREATE INDEX IF NOT EXISTS idx_qsos_deleted_at_ms ON qsos (deleted_at_ms);")
            .map_err(map_sqlite_error)?;
        return Ok(());
    }

    connection
        .execute(SOFT_DELETE_MIGRATION)
        .map_err(map_sqlite_error)?;
    Ok(())
}

fn has_column(
    connection: &ConnectionThreadSafe,
    table: &str,
    column: &str,
) -> Result<bool, StorageError> {
    let mut statement = connection
        .prepare("SELECT 1 FROM pragma_table_info(?) WHERE name = ? LIMIT 1")
        .map_err(map_sqlite_error)?;
    statement
        .bind((1, Value::String(table.to_string())))
        .map_err(map_sqlite_error)?;
    statement
        .bind((2, Value::String(column.to_string())))
        .map_err(map_sqlite_error)?;
    let state = statement.next().map_err(map_sqlite_error)?;
    Ok(matches!(state, State::Row))
}

fn ensure_parent_directory(path: &Path) -> Result<(), StorageError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|err| StorageError::backend(err.to_string()))?;
        }
    }

    Ok(())
}

fn map_sqlite_error(error: sqlite::Error) -> StorageError {
    let message = match (error.code, error.message) {
        (Some(code), Some(message)) => format!("{message} (code {code})"),
        (Some(code), None) => format!("an SQLite error (code {code})"),
        (None, Some(message)) => message,
        (None, None) => "an SQLite error".to_string(),
    };

    StorageError::backend(message)
}
