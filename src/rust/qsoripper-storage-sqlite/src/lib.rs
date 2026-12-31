//! `SQLite` storage adapter for `QsoRipper` engine services.

mod activation;
mod builder;
mod migrations;

use prost::Message;
use qsoripper_core::domain::import::{ImportKey, FINGERPRINT_FIELD};
use qsoripper_core::domain::lookup::normalize_callsign;
use qsoripper_core::proto::qsoripper::domain::{LookupResult, QsoRecord, SyncStatus};
use qsoripper_core::storage::{
    CreateOnceResult, CreateOperation, CreateSyncProvider, DeletedRecordsFilter, EngineStorage,
    LogbookCounts, LogbookStore, LookupSnapshot, LookupSnapshotStore, QsoHistoryPage, QsoListQuery,
    QsoSortOrder, StorageError, SyncMetadata, UploadClaim, UploadCompletion,
};
use sqlite::{ConnectionThreadSafe, ReadableWithIndex, State, Statement, Value};
use std::sync::{Mutex, MutexGuard};
use std::{path::PathBuf, sync::Arc};

pub use builder::SqliteStorageBuilder;

fn apply_claim_result(
    connection: &ConnectionThreadSafe,
    claim: &UploadClaim,
    completion: &UploadCompletion,
) -> Result<(), StorageError> {
    if let UploadCompletion::Succeeded { qrz_logid } = completion {
        if claim.provider == CreateSyncProvider::Qrz {
            if let Some(logid) = qrz_logid.as_deref().filter(|id| !id.trim().is_empty()) {
                if qrz_logid_is_linked(connection, &claim.attempted_qso.local_id, logid)? {
                    return Err(StorageError::duplicate("QRZ logbook ID", logid));
                }
            }
        }
        let bytes = query_optional::<Vec<u8>>(
            connection,
            "SELECT record FROM qsos WHERE local_id=?",
            &[Value::from(claim.attempted_qso.local_id.as_str())],
            0,
        )
        .map_err(map_sqlite_error)?
        .ok_or_else(|| StorageError::backend("Upload QSO no longer exists"))?;
        let mut current = decode_qso(&bytes)?;
        qsoripper_core::storage::apply_upload_success(&mut current, claim, qrz_logid.as_deref())?;
        if !update_qso_record(connection, &current)? {
            return Err(StorageError::backend("Upload QSO no longer exists"));
        }
    } else if (*completion == UploadCompletion::NotSent
        && claim.provider == CreateSyncProvider::Qrz)
        || *completion == UploadCompletion::LotwNotSent
    {
        let bytes = query_optional::<Vec<u8>>(
            connection,
            "SELECT record FROM qsos WHERE local_id=?",
            &[Value::from(claim.attempted_qso.local_id.as_str())],
            0,
        )
        .map_err(map_sqlite_error)?
        .ok_or_else(|| StorageError::backend("Upload QSO no longer exists"))?;
        let mut current = decode_qso(&bytes)?;
        let changed = if *completion == UploadCompletion::LotwNotSent {
            if claim.provider != CreateSyncProvider::Lotw {
                return Err(StorageError::backend("Expected a LoTW upload claim"));
            }
            let pending = qsoripper_core::storage::upload_is_eligible(&current, claim.provider);
            if pending {
                current.lotw_sync_status =
                    qsoripper_core::proto::qsoripper::domain::LotwSyncStatus::Failed.into();
            }
            pending
        } else {
            qsoripper_core::storage::clear_unneeded_remote_delete(&mut current)
        };
        if changed && !update_qso_record(connection, &current)? {
            return Err(StorageError::backend("Upload QSO no longer exists"));
        }
    }
    Ok(())
}

/// SQLite-backed storage implementation for engine-owned persistence.
pub struct SqliteStorage {
    pub(crate) connection: Mutex<ConnectionThreadSafe>,
    pub(crate) upload_lock_dir: Option<PathBuf>,
    pub(crate) memory_upload_locks: Vec<Arc<tokio::sync::Mutex<()>>>,
}

struct SqliteUploadLease(ConnectionThreadSafe);

impl Drop for SqliteUploadLease {
    fn drop(&mut self) {
        let _ = self.0.execute("ROLLBACK");
    }
}

impl SqliteStorage {
    fn connection(&self) -> Result<MutexGuard<'_, ConnectionThreadSafe>, StorageError> {
        self.connection
            .lock()
            .map_err(|_| StorageError::backend("SQLite connection mutex was poisoned"))
    }

    fn patch_qrz_metadata(
        &self,
        local_id: &str,
        expected_updated_at: Option<&prost_types::Timestamp>,
        qrz_logid: &str,
        after_read: impl FnOnce(),
    ) -> Result<Option<QsoRecord>, StorageError> {
        let connection = self.connection()?;
        let mut after_read = Some(after_read);
        for _ in 0..16 {
            ensure_no_qrz_delete_attempt(&connection, local_id)?;
            let payload = query_optional::<Vec<u8>>(
                &connection,
                "SELECT record FROM qsos WHERE local_id = ?",
                &[Value::from(local_id)],
                0,
            )
            .map_err(map_sqlite_error)?;
            let Some(bytes) = payload else {
                return Ok(None);
            };
            let mut record = decode_qso(&bytes)?;
            if let Some(callback) = after_read.take() {
                callback();
            }
            let unchanged = record.updated_at.as_ref() == expected_updated_at;
            record.qrz_logid = Some(qrz_logid.to_string());
            if record.deleted_at.is_some() {
                record.pending_remote_delete = true;
                if record.sync_status != SyncStatus::Conflict as i32 {
                    record.sync_status = SyncStatus::Modified as i32;
                }
            } else if unchanged {
                record.sync_status = SyncStatus::Synced as i32;
            } else if record.sync_status != SyncStatus::Conflict as i32 {
                record.sync_status = SyncStatus::Modified as i32;
            }
            let changed = execute_statement(&connection,
            "UPDATE qsos SET qrz_logid = ?, sync_status = ?, pending_remote_delete = ?, record = ? WHERE local_id = ? AND record = ? AND NOT EXISTS(SELECT 1 FROM qso_qrz_delete_attempts WHERE local_id=qsos.local_id)",
            &[Value::from(record.qrz_logid.as_deref()), Value::Integer(i64::from(record.sync_status)), Value::Integer(i64::from(record.pending_remote_delete)), Value::Binary(encode_message(&record)), Value::from(local_id), Value::Binary(bytes)])
            .map_err(map_sqlite_error)?;
            if changed > 0 {
                return Ok(Some(record));
            }
        }
        Err(StorageError::backend(
            "QSO changed repeatedly while updating QRZ metadata",
        ))
    }

    fn patch_deletion(
        &self,
        local_id: &str,
        deleted_at: Option<prost_types::Timestamp>,
        pending_remote_delete: bool,
        after_read: impl FnOnce(),
    ) -> Result<bool, StorageError> {
        let connection = self.connection()?;
        with_immediate_transaction(&connection, || {
            ensure_no_qrz_delete_attempt(&connection, local_id)?;
            let payload = query_optional::<Vec<u8>>(
                &connection,
                "SELECT record FROM qsos WHERE local_id = ?",
                &[Value::from(local_id)],
                0,
            )
            .map_err(map_sqlite_error)?;
            let Some(bytes) = payload else {
                return Ok(false);
            };
            let mut record = decode_qso(&bytes)?;
            after_read();
            record.deleted_at = deleted_at;
            record.pending_remote_delete = pending_remote_delete;
            update_qso_record(&connection, &record)
        })
    }
}

fn query_create_operation(
    connection: &ConnectionThreadSafe,
    operation_id: &str,
) -> Result<Option<CreateOperation>, StorageError> {
    let mut statement = prepare_statement(connection, "SELECT request_digest, local_id, qrz_sync_state, lotw_sync_state, qrz_logid FROM qso_create_operations WHERE operation_id=?", &[Value::from(operation_id)]).map_err(map_sqlite_error)?;
    match statement.next().map_err(map_sqlite_error)? {
        State::Done => Ok(None),
        State::Row => Ok(Some(CreateOperation {
            operation_id: operation_id.to_string(),
            request_digest: statement.read::<Vec<u8>, _>(0).map_err(map_sqlite_error)?,
            local_id: statement.read::<String, _>(1).map_err(map_sqlite_error)?,
            qrz_sync_state: i32::try_from(statement.read::<i64, _>(2).map_err(map_sqlite_error)?)
                .map_err(|_| {
                StorageError::CorruptData("invalid QRZ sync state".into())
            })?,
            lotw_sync_state: i32::try_from(statement.read::<i64, _>(3).map_err(map_sqlite_error)?)
                .map_err(|_| StorageError::CorruptData("invalid LoTW sync state".into()))?,
            qrz_logid: statement
                .read::<Option<String>, _>(4)
                .map_err(map_sqlite_error)?,
        })),
    }
}

fn ensure_no_qrz_delete_attempt(
    connection: &ConnectionThreadSafe,
    local_id: &str,
) -> Result<(), StorageError> {
    if query_optional::<String>(
        connection,
        "SELECT qrz_logid FROM qso_qrz_delete_attempts WHERE local_id=?",
        &[Value::from(local_id)],
        0,
    )
    .map_err(map_sqlite_error)?
    .is_some()
    {
        return Err(StorageError::backend("QRZ deletion status is unknown"));
    }
    Ok(())
}

fn read_upload_claim(statement: &Statement<'_>) -> Result<UploadClaim, StorageError> {
    let provider = match statement.read::<i64, _>(1).map_err(map_sqlite_error)? {
        1 => CreateSyncProvider::Qrz,
        2 => CreateSyncProvider::Lotw,
        _ => return Err(StorageError::CorruptData("invalid upload provider".into())),
    };
    let local_id = statement.read::<String, _>(0).map_err(map_sqlite_error)?;
    let attempted_qso = decode_qso(&statement.read::<Vec<u8>, _>(3).map_err(map_sqlite_error)?)?;
    if attempted_qso.local_id != local_id {
        return Err(StorageError::CorruptData(
            "upload claim QSO ID does not match".into(),
        ));
    }
    Ok(UploadClaim {
        provider,
        revision: statement.read::<String, _>(2).map_err(map_sqlite_error)?,
        attempted_qso,
        attempted_at: prost_types::Timestamp {
            seconds: statement.read::<i64, _>(4).map_err(map_sqlite_error)?,
            nanos: i32::try_from(statement.read::<i64, _>(5).map_err(map_sqlite_error)?)
                .map_err(|_| StorageError::CorruptData("invalid upload timestamp".into()))?,
        },
        create_operation_id: statement
            .read::<Option<String>, _>(6)
            .map_err(map_sqlite_error)?,
    })
}

fn query_upload_claim(
    connection: &ConnectionThreadSafe,
    local_id: &str,
    provider: CreateSyncProvider,
) -> Result<Option<UploadClaim>, StorageError> {
    let mut statement = prepare_statement(connection, "SELECT local_id,provider,revision,attempted_qso,attempted_at_seconds,attempted_at_nanos,create_operation_id FROM qso_upload_claims WHERE local_id=? AND provider=?", &[Value::from(local_id), Value::Integer(i64::from(provider.number()))]).map_err(map_sqlite_error)?;
    match statement.next().map_err(map_sqlite_error)? {
        State::Done => Ok(None),
        State::Row => read_upload_claim(&statement).map(Some),
    }
}

fn qrz_logid_is_linked(
    connection: &ConnectionThreadSafe,
    local_id: &str,
    logid: &str,
) -> Result<bool, StorageError> {
    let values = &[
        Value::from(qsoripper_core::storage::normalize_qrz_logid(logid)),
        Value::from(local_id),
    ];
    if query_optional::<i64>(
        connection,
        "SELECT EXISTS(SELECT 1 FROM qsos WHERE (CASE WHEN qrz_logid <> '' AND qrz_logid NOT GLOB '*[^0-9]*' THEN COALESCE(NULLIF(ltrim(qrz_logid,'0'),''),'0') ELSE qrz_logid END)=? AND local_id<>?)",
        values,
        0,
    )
    .map_err(map_sqlite_error)?
    .unwrap_or(1)
        != 0
    {
        return Ok(true);
    }
    let mut legacy = prepare_statement(connection, "SELECT record FROM qsos INDEXED BY idx_qsos_legacy_qrz_candidates WHERE (instr(record,X'4150505F51525A4C4F475F4C4F474944')>0 OR instr(record,X'4150505F51525A5F4C4F474944')>0) AND local_id<>?", &[Value::from(local_id)]).map_err(map_sqlite_error)?;
    while legacy.next().map_err(map_sqlite_error)? == State::Row {
        let bytes = legacy.read::<Vec<u8>, _>(0).map_err(map_sqlite_error)?;
        if qsoripper_core::storage::qso_uses_qrz_logid(&decode_qso(&bytes)?, logid) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn insert_upload_claim(
    connection: &ConnectionThreadSafe,
    claim: &UploadClaim,
) -> Result<(), StorageError> {
    execute_statement(connection, "INSERT INTO qso_upload_claims (local_id,provider,revision,attempted_qso,attempted_at_seconds,attempted_at_nanos,create_operation_id) VALUES (?,?,?,?,?,?,?)", &[
        Value::from(claim.attempted_qso.local_id.as_str()), Value::Integer(i64::from(claim.provider.number())),
        Value::from(claim.revision.as_str()), Value::Binary(encode_message(&claim.attempted_qso)),
        Value::Integer(claim.attempted_at.seconds), Value::Integer(i64::from(claim.attempted_at.nanos)),
        Value::from(claim.create_operation_id.as_deref()),
    ]).map_err(map_sqlite_error)?;
    Ok(())
}

fn upload_transaction<T>(
    connection: &ConnectionThreadSafe,
    action: impl FnOnce() -> Result<T, StorageError>,
) -> Result<T, StorageError> {
    execute_statement(connection, "BEGIN IMMEDIATE", &[]).map_err(map_sqlite_error)?;
    match action() {
        Ok(value) => {
            if let Err(error) = execute_statement(connection, "COMMIT", &[]) {
                let _ = execute_statement(connection, "ROLLBACK", &[]);
                return Err(map_sqlite_error(error));
            }
            Ok(value)
        }
        Err(error) => {
            let _ = execute_statement(connection, "ROLLBACK", &[]);
            Err(error)
        }
    }
}

fn external_identity(qso: &QsoRecord) -> Value {
    match ImportKey::external(qso) {
        Some(ImportKey::External(id)) => Value::String(id),
        _ => Value::Null,
    }
}

fn import_fingerprint(qso: &QsoRecord) -> Value {
    Value::from(qso.extra_fields.get(FINGERPRINT_FIELD).map(String::as_str))
}

fn insert_qso_row(connection: &ConnectionThreadSafe, qso: &QsoRecord) -> Result<(), StorageError> {
    execute_statement(connection, "INSERT INTO qsos (local_id, qrz_logid, qrz_bookid, station_callsign, worked_callsign, utc_timestamp_ms, band, mode, contest_id, created_at_ms, updated_at_ms, sync_status, record, deleted_at_ms, pending_remote_delete, external_identity, import_fingerprint, activation_session_id) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)", &[
        Value::from(qso.local_id.as_str()), Value::from(qso.qrz_logid.as_deref()), Value::from(qso.qrz_bookid.as_deref()), Value::from(qso.station_callsign.as_str()), Value::from(qso.worked_callsign.as_str()), Value::from(timestamp_to_millis(qso.utc_timestamp.as_ref())), Value::Integer(i64::from(qso.band)), Value::Integer(i64::from(qso.mode)), Value::from(qso.contest_id.as_deref()), Value::from(timestamp_to_millis(qso.created_at.as_ref())), Value::from(timestamp_to_millis(qso.updated_at.as_ref())), Value::Integer(i64::from(qso.sync_status)), Value::Binary(encode_message(qso)), Value::from(timestamp_to_millis(qso.deleted_at.as_ref())), Value::Integer(i64::from(qso.pending_remote_delete)),
        external_identity(qso), import_fingerprint(qso), Value::from(qso.activation_session_id.as_deref()),
    ]).map_err(|error| map_insert_error(error, &qso.local_id))?;
    Ok(())
}

impl EngineStorage for SqliteStorage {
    fn logbook(&self) -> &dyn LogbookStore {
        self
    }

    fn lookup_snapshots(&self) -> &dyn LookupSnapshotStore {
        self
    }

    fn backend_name(&self) -> &'static str {
        "sqlite"
    }
}

#[tonic::async_trait]
impl LogbookStore for SqliteStorage {
    fn activations(&self) -> Option<&dyn qsoripper_core::storage::ActivationStore> {
        Some(self)
    }

    async fn has_unresolved_qrz_delete(&self, local_id: &str) -> Result<bool, StorageError> {
        let connection = self.connection()?;
        Ok(query_optional::<String>(
            &connection,
            "SELECT qrz_logid FROM qso_qrz_delete_attempts WHERE local_id=?",
            &[Value::from(local_id)],
            0,
        )
        .map_err(map_sqlite_error)?
        .is_some())
    }

    async fn begin_qrz_delete(&self, local_id: &str) -> Result<Option<String>, StorageError> {
        let connection = self.connection()?;
        upload_transaction(&connection, || {
            let prior = query_optional::<String>(
                &connection,
                "SELECT qrz_logid FROM qso_qrz_delete_attempts WHERE local_id=?",
                &[Value::from(local_id)],
                0,
            )
            .map_err(map_sqlite_error)?;
            let claims = query_optional::<i64>(
                &connection,
                "SELECT EXISTS(SELECT 1 FROM qso_upload_claims WHERE local_id=?)",
                &[Value::from(local_id)],
                0,
            )
            .map_err(map_sqlite_error)?
            .unwrap_or(1);
            if claims != 0 {
                return Err(StorageError::backend(
                    "Resolve the QSO upload before QRZ deletion",
                ));
            }
            let Some(bytes) = query_optional::<Vec<u8>>(
                &connection,
                "SELECT record FROM qsos WHERE local_id=?",
                &[Value::from(local_id)],
                0,
            )
            .map_err(map_sqlite_error)?
            else {
                return if prior.is_some() {
                    Err(StorageError::backend("QRZ deletion status is unknown"))
                } else {
                    Ok(None)
                };
            };
            let qso = decode_qso(&bytes)?;
            let logid = qsoripper_core::storage::known_qrz_logid(&qso)?;
            if qso.deleted_at.is_none() || !qso.pending_remote_delete || logid.is_none() {
                return if prior.is_some() {
                    Err(StorageError::backend("QRZ deletion status is unknown"))
                } else {
                    Ok(None)
                };
            }
            let logid = logid.unwrap_or_default();
            if prior.as_deref().is_some_and(|previous| previous != logid) {
                return Err(StorageError::backend("QRZ deletion status is unknown"));
            }
            if qrz_logid_is_linked(&connection, local_id, logid)? {
                return Err(StorageError::duplicate("QRZ logbook ID", logid));
            }
            execute_statement(
                &connection,
                "INSERT OR IGNORE INTO qso_qrz_delete_attempts(local_id,qrz_logid) VALUES(?,?)",
                &[Value::from(local_id), Value::from(logid)],
            )
            .map_err(map_sqlite_error)?;
            Ok(Some(logid.to_string()))
        })
    }

    async fn complete_qrz_delete(&self, local_id: &str, logid: &str) -> Result<bool, StorageError> {
        let connection = self.connection()?;
        upload_transaction(&connection, || {
            let prior = query_optional::<String>(
                &connection,
                "SELECT qrz_logid FROM qso_qrz_delete_attempts WHERE local_id=?",
                &[Value::from(local_id)],
                0,
            )
            .map_err(map_sqlite_error)?;
            if prior.as_deref() != Some(logid) {
                return Ok(false);
            }
            let Some(bytes) = query_optional::<Vec<u8>>(
                &connection,
                "SELECT record FROM qsos WHERE local_id=?",
                &[Value::from(local_id)],
                0,
            )
            .map_err(map_sqlite_error)?
            else {
                return Ok(false);
            };
            let mut current = decode_qso(&bytes)?;
            if current.deleted_at.is_none()
                || !current.pending_remote_delete
                || current.qrz_logid.as_deref() != Some(logid)
            {
                return Ok(false);
            }
            current.qrz_logid = None;
            current.pending_remote_delete = false;
            current.extra_fields.remove("APP_QRZLOG_LOGID");
            current.extra_fields.remove("APP_QRZ_LOGID");
            if !update_qso_record(&connection, &current)? {
                return Ok(false);
            }
            execute_statement(
                &connection,
                "DELETE FROM qso_qrz_delete_attempts WHERE local_id=? AND qrz_logid=?",
                &[Value::from(local_id), Value::from(logid)],
            )
            .map_err(map_sqlite_error)?;
            Ok(true)
        })
    }

    async fn try_upload_lease(
        &self,
        local_id: &str,
        provider: CreateSyncProvider,
    ) -> Result<Option<Box<dyn Send>>, StorageError> {
        let logbook_id = self.logbook_identity().await?;
        let stripe = qsoripper_core::storage::upload_lock_stripe(&logbook_id, provider, local_id);
        let Some(dir) = &self.upload_lock_dir else {
            let lease = self.memory_upload_locks[usize::from(stripe)]
                .clone()
                .try_lock_owned();
            return Ok(lease.ok().map(|guard| Box::new(guard) as Box<dyn Send>));
        };
        std::fs::create_dir_all(dir).map_err(|error| StorageError::backend(error.to_string()))?;
        let path = dir.join(format!("{stripe:02x}.db"));
        let mut connection =
            sqlite::Connection::open_thread_safe(path).map_err(map_sqlite_error)?;
        connection.set_busy_timeout(0).map_err(map_sqlite_error)?;
        match connection.execute("BEGIN IMMEDIATE") {
            Ok(()) => Ok(Some(Box::new(SqliteUploadLease(connection)))),
            Err(error) if matches!(error.code, Some(5 | 6)) => Ok(None),
            Err(error) => Err(map_sqlite_error(error)),
        }
    }

    async fn list_upload_claims(&self) -> Result<Vec<UploadClaim>, StorageError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare("SELECT local_id,provider,revision,attempted_qso,attempted_at_seconds,attempted_at_nanos,create_operation_id FROM qso_upload_claims ORDER BY attempted_at_seconds,attempted_at_nanos,local_id,provider").map_err(map_sqlite_error)?;
        let mut claims = Vec::new();
        while statement.next().map_err(map_sqlite_error)? == State::Row {
            claims.push(read_upload_claim(&statement)?);
        }
        Ok(claims)
    }

    async fn begin_upload_claim(
        &self,
        local_id: &str,
        provider: CreateSyncProvider,
        create_operation_id: Option<&str>,
    ) -> Result<Option<UploadClaim>, StorageError> {
        let connection = self.connection()?;
        upload_transaction(&connection, || {
            ensure_no_qrz_delete_attempt(&connection, local_id)?;
            if let Some(mut existing) = query_upload_claim(&connection, local_id, provider)? {
                let pending = match create_operation_id {
                    Some(id) => query_create_operation(&connection, id)?.is_some_and(|operation| {
                        match provider {
                            CreateSyncProvider::Qrz => operation.qrz_sync_state == 2,
                            CreateSyncProvider::Lotw => operation.lotw_sync_state == 2,
                        }
                    }),
                    None => false,
                };
                if !pending || existing.create_operation_id.as_deref() != create_operation_id {
                    return Ok(None);
                }
                let Some(bytes) = query_optional::<Vec<u8>>(
                    &connection,
                    "SELECT record FROM qsos WHERE local_id=?",
                    &[Value::from(local_id)],
                    0,
                )
                .map_err(map_sqlite_error)?
                else {
                    return Ok(None);
                };
                let current = decode_qso(&bytes)?;
                if !qsoripper_core::storage::upload_is_eligible(&current, provider) {
                    let update = match provider { CreateSyncProvider::Qrz => "UPDATE qso_create_operations SET qrz_sync_state=5 WHERE operation_id=?", CreateSyncProvider::Lotw => "UPDATE qso_create_operations SET lotw_sync_state=5 WHERE operation_id=?" };
                    execute_statement(
                        &connection,
                        update,
                        &[Value::from(create_operation_id.unwrap_or_default())],
                    )
                    .map_err(map_sqlite_error)?;
                    return Ok(None);
                }
                if provider == CreateSyncProvider::Qrz {
                    if let Some(logid) = qsoripper_core::storage::known_qrz_logid(&current)? {
                        if qrz_logid_is_linked(&connection, local_id, logid)? {
                            return Err(StorageError::duplicate("QRZ logbook ID", logid));
                        }
                    }
                }
                existing.attempted_qso = current;
                execute_statement(&connection, "UPDATE qso_upload_claims SET attempted_qso=? WHERE local_id=? AND provider=? AND revision=?", &[Value::Binary(encode_message(&existing.attempted_qso)), Value::from(local_id), Value::Integer(i64::from(provider.number())), Value::from(existing.revision.as_str())]).map_err(map_sqlite_error)?;
                return Ok(Some(existing));
            }
            if create_operation_id.is_some() {
                return Ok(None);
            }
            let unresolved_sql = match provider {
                CreateSyncProvider::Qrz => "SELECT EXISTS(SELECT 1 FROM qso_create_operations WHERE local_id=? AND qrz_sync_state IN (2,5))",
                CreateSyncProvider::Lotw => "SELECT EXISTS(SELECT 1 FROM qso_create_operations WHERE local_id=? AND lotw_sync_state IN (2,5))",
            };
            if query_optional::<i64>(&connection, unresolved_sql, &[Value::from(local_id)], 0)
                .map_err(map_sqlite_error)?
                .unwrap_or(1)
                != 0
            {
                return Ok(None);
            }
            let Some(bytes) = query_optional::<Vec<u8>>(
                &connection,
                "SELECT record FROM qsos WHERE local_id=?",
                &[Value::from(local_id)],
                0,
            )
            .map_err(map_sqlite_error)?
            else {
                return Ok(None);
            };
            let qso = decode_qso(&bytes)?;
            if !qsoripper_core::storage::upload_is_eligible(&qso, provider) {
                return Ok(None);
            }
            if provider == CreateSyncProvider::Qrz {
                if let Some(logid) = qsoripper_core::storage::known_qrz_logid(&qso)? {
                    if qrz_logid_is_linked(&connection, local_id, logid)? {
                        return Err(StorageError::duplicate("QRZ logbook ID", logid));
                    }
                }
            }
            let claim = UploadClaim {
                provider,
                revision: qsoripper_core::domain::qso::new_local_id(),
                attempted_qso: qso,
                attempted_at: qsoripper_core::storage::upload_timestamp(),
                create_operation_id: None,
            };
            insert_upload_claim(&connection, &claim)?;
            Ok(Some(claim))
        })
    }

    async fn complete_upload_claim(
        &self,
        claim: &UploadClaim,
        completion: UploadCompletion,
        audit_action: Option<i32>,
    ) -> Result<bool, StorageError> {
        let connection = self.connection()?;
        upload_transaction(&connection, || {
            let Some(stored) =
                query_upload_claim(&connection, &claim.attempted_qso.local_id, claim.provider)?
            else {
                return Ok(false);
            };
            if stored.revision != claim.revision {
                return Ok(false);
            }
            ensure_no_qrz_delete_attempt(&connection, &stored.attempted_qso.local_id)?;
            if audit_action.is_some() && completion == UploadCompletion::Unknown {
                return Err(StorageError::backend(
                    "An unknown upload cannot be reconciled without a decision",
                ));
            }
            if matches!(
                completion,
                UploadCompletion::NotSent | UploadCompletion::LotwNotSent
            ) && audit_action.is_none()
            {
                if let Some(operation_id) = &stored.create_operation_id {
                    let pending = query_create_operation(&connection, operation_id)?.is_some_and(
                        |operation| match stored.provider {
                            CreateSyncProvider::Qrz => operation.qrz_sync_state == 2,
                            CreateSyncProvider::Lotw => operation.lotw_sync_state == 2,
                        },
                    );
                    if !pending {
                        return Ok(false);
                    }
                }
            }
            apply_claim_result(&connection, &stored, &completion)?;
            let sync_state = match &completion {
                UploadCompletion::Succeeded { .. } => 3,
                UploadCompletion::NotSent | UploadCompletion::LotwNotSent => 4,
                UploadCompletion::Unknown => 5,
            };
            if let Some(operation_id) = &stored.create_operation_id {
                let sql = match stored.provider {
                    CreateSyncProvider::Qrz => "UPDATE qso_create_operations SET qrz_sync_state=? WHERE operation_id=? AND local_id=?",
                    CreateSyncProvider::Lotw => "UPDATE qso_create_operations SET lotw_sync_state=? WHERE operation_id=? AND local_id=?",
                };
                if execute_statement(
                    &connection,
                    sql,
                    &[
                        Value::Integer(sync_state),
                        Value::from(operation_id.as_str()),
                        Value::from(stored.attempted_qso.local_id.as_str()),
                    ],
                )
                .map_err(map_sqlite_error)?
                    != 1
                {
                    return Err(StorageError::backend(
                        "Upload create operation no longer exists",
                    ));
                }
            }
            if let Some(action) = audit_action {
                let now = qsoripper_core::storage::upload_timestamp();
                let qrz_logid = match &completion {
                    UploadCompletion::Succeeded { qrz_logid } => qrz_logid.as_deref(),
                    _ => None,
                };
                execute_statement(&connection, "INSERT INTO qso_upload_reconciliations (revision,local_id,provider,action,qrz_logid,resolved_at_seconds,resolved_at_nanos) VALUES (?,?,?,?,?,?,?)", &[
                    Value::from(stored.revision.as_str()), Value::from(stored.attempted_qso.local_id.as_str()), Value::Integer(i64::from(stored.provider.number())), Value::Integer(i64::from(action)), Value::from(qrz_logid), Value::Integer(now.seconds), Value::Integer(i64::from(now.nanos)),
                ]).map_err(map_sqlite_error)?;
            }
            if completion != UploadCompletion::Unknown {
                execute_statement(
                    &connection,
                    "DELETE FROM qso_upload_claims WHERE local_id=? AND provider=? AND revision=?",
                    &[
                        Value::from(stored.attempted_qso.local_id.as_str()),
                        Value::Integer(i64::from(stored.provider.number())),
                        Value::from(stored.revision.as_str()),
                    ],
                )
                .map_err(map_sqlite_error)?;
            }
            Ok(true)
        })
    }

    async fn logbook_identity(&self) -> Result<String, StorageError> {
        let connection = self.connection()?;
        query_optional::<String>(
            &connection,
            "SELECT logbook_id FROM qso_logbook_identity WHERE singleton=1",
            &[],
            0,
        )
        .map_err(map_sqlite_error)?
        .ok_or_else(|| StorageError::CorruptData("missing logbook identity".into()))
    }

    async fn get_create_operation(
        &self,
        operation_id: &str,
    ) -> Result<Option<CreateOperation>, StorageError> {
        let connection = self.connection()?;
        query_create_operation(&connection, operation_id)
    }

    async fn has_unresolved_create_sync(
        &self,
        local_id: &str,
        provider: CreateSyncProvider,
    ) -> Result<bool, StorageError> {
        let connection = self.connection()?;
        let sql = match provider {
            CreateSyncProvider::Qrz => {
                "SELECT EXISTS(SELECT 1 FROM qso_create_operations WHERE local_id=? AND qrz_sync_state IN (2, 5))"
            }
            CreateSyncProvider::Lotw => {
                "SELECT EXISTS(SELECT 1 FROM qso_create_operations WHERE local_id=? AND lotw_sync_state IN (2, 5))"
            }
        };
        Ok(
            query_optional::<i64>(&connection, sql, &[Value::from(local_id)], 0)
                .map_err(map_sqlite_error)?
                .ok_or_else(|| {
                    StorageError::CorruptData("missing create sync query result".into())
                })?
                != 0,
        )
    }

    async fn create_qso_once(
        &self,
        expected_logbook_id: &str,
        operation: &CreateOperation,
        qso: &QsoRecord,
    ) -> Result<CreateOnceResult, StorageError> {
        if operation.local_id.is_empty() || operation.local_id != qso.local_id {
            return Err(StorageError::backend(
                "create operation QSO ID does not match",
            ));
        }
        let connection = self.connection()?;
        execute_statement(&connection, "BEGIN IMMEDIATE", &[]).map_err(map_sqlite_error)?;
        let result = (|| {
            let identity = query_optional::<String>(
                &connection,
                "SELECT logbook_id FROM qso_logbook_identity WHERE singleton=1",
                &[],
                0,
            )
            .map_err(map_sqlite_error)?;
            if identity.as_deref() != Some(expected_logbook_id) {
                return Ok(CreateOnceResult::WrongLogbook);
            }
            if let Some(existing) = query_create_operation(&connection, &operation.operation_id)? {
                return Ok(if existing.request_digest == operation.request_digest {
                    CreateOnceResult::Replayed(existing)
                } else {
                    CreateOnceResult::DifferentRequest
                });
            }
            insert_qso_row(&connection, qso)?;
            execute_statement(&connection, "INSERT INTO qso_create_operations (operation_id, request_digest, local_id, qrz_sync_state, lotw_sync_state, qrz_logid) VALUES (?, ?, ?, ?, ?, ?)", &[
                Value::from(operation.operation_id.as_str()), Value::Binary(operation.request_digest.clone()), Value::from(operation.local_id.as_str()), Value::Integer(i64::from(operation.qrz_sync_state)), Value::Integer(i64::from(operation.lotw_sync_state)), Value::Null,
            ]).map_err(map_sqlite_error)?;
            for (provider, sync_state) in [
                (CreateSyncProvider::Qrz, operation.qrz_sync_state),
                (CreateSyncProvider::Lotw, operation.lotw_sync_state),
            ] {
                if sync_state == 2 {
                    insert_upload_claim(
                        &connection,
                        &UploadClaim {
                            provider,
                            revision: operation.operation_id.clone(),
                            attempted_qso: qso.clone(),
                            attempted_at: qsoripper_core::storage::upload_timestamp(),
                            create_operation_id: Some(operation.operation_id.clone()),
                        },
                    )?;
                }
            }
            let mut stored = operation.clone();
            stored.qrz_logid = None;
            Ok(CreateOnceResult::Inserted(stored))
        })();
        match result {
            Ok(value) => {
                if let Err(error) = execute_statement(&connection, "COMMIT", &[]) {
                    let _ = execute_statement(&connection, "ROLLBACK", &[]);
                    return Err(map_sqlite_error(error));
                }
                Ok(value)
            }
            Err(error) => {
                let _ = execute_statement(&connection, "ROLLBACK", &[]);
                Err(error)
            }
        }
    }

    async fn reject_qso_once(
        &self,
        expected_logbook_id: &str,
        operation: &CreateOperation,
    ) -> Result<CreateOnceResult, StorageError> {
        let connection = self.connection()?;
        execute_statement(&connection, "BEGIN IMMEDIATE", &[]).map_err(map_sqlite_error)?;
        let result = (|| {
            let identity = query_optional::<String>(
                &connection,
                "SELECT logbook_id FROM qso_logbook_identity WHERE singleton=1",
                &[],
                0,
            )
            .map_err(map_sqlite_error)?;
            if identity.as_deref() != Some(expected_logbook_id) {
                return Ok(CreateOnceResult::WrongLogbook);
            }
            if let Some(existing) = query_create_operation(&connection, &operation.operation_id)? {
                return Ok(if existing.request_digest == operation.request_digest {
                    CreateOnceResult::Replayed(existing)
                } else {
                    CreateOnceResult::DifferentRequest
                });
            }
            execute_statement(&connection, "INSERT INTO qso_create_operations (operation_id, request_digest, local_id, qrz_sync_state, lotw_sync_state, qrz_logid) VALUES (?, ?, '', 0, 0, NULL)", &[
                Value::from(operation.operation_id.as_str()), Value::Binary(operation.request_digest.clone()),
            ]).map_err(map_sqlite_error)?;
            let mut rejected = operation.clone();
            rejected.local_id.clear();
            rejected.qrz_sync_state = 0;
            rejected.lotw_sync_state = 0;
            rejected.qrz_logid = None;
            Ok(CreateOnceResult::Inserted(rejected))
        })();
        match result {
            Ok(value) => {
                if let Err(error) = execute_statement(&connection, "COMMIT", &[]) {
                    let _ = execute_statement(&connection, "ROLLBACK", &[]);
                    return Err(map_sqlite_error(error));
                }
                Ok(value)
            }
            Err(error) => {
                let _ = execute_statement(&connection, "ROLLBACK", &[]);
                Err(error)
            }
        }
    }

    async fn complete_create_operation(
        &self,
        operation: &CreateOperation,
    ) -> Result<(), StorageError> {
        let connection = self.connection()?;
        let updated = execute_statement(&connection, "UPDATE qso_create_operations SET qrz_sync_state=?, lotw_sync_state=?, qrz_logid=? WHERE operation_id=? AND request_digest=? AND local_id=?", &[
            Value::Integer(i64::from(operation.qrz_sync_state)), Value::Integer(i64::from(operation.lotw_sync_state)), Value::Null, Value::from(operation.operation_id.as_str()), Value::Binary(operation.request_digest.clone()), Value::from(operation.local_id.as_str()),
        ]).map_err(map_sqlite_error)?;
        if updated == 0 {
            return Err(StorageError::backend("create operation not found"));
        }
        Ok(())
    }
    fn supports_atomic_qso_compare_and_swap(&self) -> bool {
        true
    }

    async fn insert_qso(&self, qso: &QsoRecord) -> Result<(), StorageError> {
        let connection = self.connection()?;
        insert_qso_row(&connection, qso)
    }

    async fn update_qso(&self, qso: &QsoRecord) -> Result<bool, StorageError> {
        let connection = self.connection()?;
        upload_transaction(&connection, || {
            ensure_no_qrz_delete_attempt(&connection, &qso.local_id)?;
            let current = query_optional::<Vec<u8>>(
                &connection,
                "SELECT record FROM qsos WHERE local_id=?",
                &[Value::from(qso.local_id.as_str())],
                0,
            )
            .map_err(map_sqlite_error)?;
            if let Some(bytes) = current {
                if decode_qso(&bytes)?.deleted_at.is_some() && qso.deleted_at.is_none() {
                    return Err(StorageError::backend("Restore the QSO before editing it"));
                }
            }
            update_qso_record(&connection, qso)
        })
    }

    async fn update_qso_if_unchanged(
        &self,
        expected: &QsoRecord,
        replacement: &QsoRecord,
    ) -> Result<bool, StorageError> {
        if expected.local_id != replacement.local_id {
            return Ok(false);
        }
        let connection = self.connection()?;
        update_qso_record_if_unchanged(&connection, expected, replacement)
    }

    async fn update_qso_if_unchanged_and_no_qrz_claim(
        &self,
        expected: &QsoRecord,
        replacement: &QsoRecord,
    ) -> Result<bool, StorageError> {
        if expected.local_id != replacement.local_id {
            return Ok(false);
        }
        let connection = self.connection()?;
        upload_transaction(&connection, || {
            ensure_no_qrz_delete_attempt(&connection, &expected.local_id)?;
            if query_upload_claim(&connection, &expected.local_id, CreateSyncProvider::Qrz)?
                .is_some()
            {
                return Ok(false);
            }
            let Some(bytes) = query_optional::<Vec<u8>>(
                &connection,
                "SELECT record FROM qsos WHERE local_id=?",
                &[Value::from(expected.local_id.as_str())],
                0,
            )
            .map_err(map_sqlite_error)?
            else {
                return Ok(false);
            };
            if !qsoripper_core::domain::qso::qso_semantically_equal(&decode_qso(&bytes)?, expected)
            {
                return Ok(false);
            }
            if let Some(logid) = qsoripper_core::storage::known_qrz_logid(replacement)? {
                if qrz_logid_is_linked(&connection, &expected.local_id, logid)? {
                    return Err(StorageError::duplicate("QRZ logbook ID", logid));
                }
            }
            update_qso_record(&connection, replacement)
        })
    }

    async fn repair_qrz_group_if_unchanged(
        &self,
        expected: &[QsoRecord],
        keeper: &QsoRecord,
    ) -> Result<bool, StorageError> {
        let connection = self.connection()?;
        upload_transaction(&connection, || {
            let mut ids = std::collections::BTreeSet::new();
            for snapshot in expected {
                let id = snapshot.local_id.as_str();
                if id.is_empty() || !ids.insert(id) {
                    return Ok(false);
                }
                let pending = query_optional::<i64>(
                    &connection,
                    "SELECT EXISTS(SELECT 1 FROM qso_upload_claims WHERE local_id=?) OR EXISTS(SELECT 1 FROM qso_qrz_delete_attempts WHERE local_id=?)",
                    &[Value::from(id), Value::from(id)],
                    0,
                )
                .map_err(map_sqlite_error)?
                .unwrap_or(1);
                if pending != 0 {
                    return Ok(false);
                }
                let Some(bytes) = query_optional::<Vec<u8>>(
                    &connection,
                    "SELECT record FROM qsos WHERE local_id=?",
                    &[Value::from(id)],
                    0,
                )
                .map_err(map_sqlite_error)?
                else {
                    return Ok(false);
                };
                if !qsoripper_core::domain::qso::qso_semantically_equal(
                    &decode_qso(&bytes)?,
                    snapshot,
                ) {
                    return Ok(false);
                }
            }
            if !ids.contains(keeper.local_id.as_str()) {
                return Ok(false);
            }
            if !update_qso_record(&connection, keeper)? {
                return Err(StorageError::backend("QRZ repair keeper disappeared"));
            }
            for id in ids {
                if id == keeper.local_id.as_str() {
                    continue;
                }
                execute_statement(
                    &connection,
                    "UPDATE qso_upload_reconciliations SET qrz_logid=NULL WHERE local_id=?",
                    &[Value::from(id)],
                )
                .map_err(map_sqlite_error)?;
                if execute_statement(
                    &connection,
                    "DELETE FROM qsos WHERE local_id=?",
                    &[Value::from(id)],
                )
                .map_err(map_sqlite_error)?
                    != 1
                {
                    return Err(StorageError::backend("QRZ repair victim disappeared"));
                }
            }
            Ok(true)
        })
    }

    async fn update_qrz_sync_metadata(
        &self,
        local_id: &str,
        expected_updated_at: Option<&prost_types::Timestamp>,
        qrz_logid: &str,
    ) -> Result<Option<QsoRecord>, StorageError> {
        self.patch_qrz_metadata(local_id, expected_updated_at, qrz_logid, || {})
    }

    async fn delete_qso(&self, local_id: &str) -> Result<bool, StorageError> {
        let connection = self.connection()?;
        upload_transaction(&connection, || {
            ensure_no_qrz_delete_attempt(&connection, local_id)?;
            if query_optional::<i64>(
                &connection,
                "SELECT EXISTS(SELECT 1 FROM qso_upload_claims WHERE local_id=?)",
                &[Value::from(local_id)],
                0,
            )
            .map_err(map_sqlite_error)?
            .unwrap_or(1)
                != 0
            {
                return Err(StorageError::backend(
                    "Resolve the QSO upload before removing it",
                ));
            }
            execute_statement(
                &connection,
                "UPDATE qso_upload_reconciliations SET qrz_logid=NULL WHERE local_id=?",
                &[Value::from(local_id)],
            )
            .map_err(map_sqlite_error)?;
            let rows = execute_statement(
                &connection,
                "DELETE FROM qsos WHERE local_id = ?",
                &[Value::from(local_id)],
            )
            .map_err(map_sqlite_error)?;

            Ok(rows > 0)
        })
    }

    async fn soft_delete_qso(
        &self,
        local_id: &str,
        deleted_at_ms: i64,
        pending_remote_delete: bool,
    ) -> Result<bool, StorageError> {
        self.patch_deletion(
            local_id,
            millis_to_timestamp(Some(deleted_at_ms)),
            pending_remote_delete,
            || {},
        )
    }

    async fn soft_delete_qso_if_unchanged(
        &self,
        expected: &QsoRecord,
        replacement: &QsoRecord,
        delete_from_qrz: bool,
    ) -> Result<Option<QsoRecord>, StorageError> {
        if expected.local_id != replacement.local_id || replacement.deleted_at.is_none() {
            return Ok(None);
        }
        let connection = self.connection()?;
        upload_transaction(&connection, || {
            ensure_no_qrz_delete_attempt(&connection, &expected.local_id)?;
            let Some(bytes) = query_optional::<Vec<u8>>(
                &connection,
                "SELECT record FROM qsos WHERE local_id=?",
                &[Value::from(expected.local_id.as_str())],
                0,
            )
            .map_err(map_sqlite_error)?
            else {
                return Ok(None);
            };
            let current = decode_qso(&bytes)?;
            if !qsoripper_core::domain::qso::qso_semantically_equal(&current, expected) {
                return Ok(None);
            }
            let mut updated = replacement.clone();
            updated.pending_remote_delete |= current.pending_remote_delete;
            if delete_from_qrz
                && (current
                    .qrz_logid
                    .as_deref()
                    .is_some_and(|id| !id.trim().is_empty())
                    || query_upload_claim(
                        &connection,
                        &expected.local_id,
                        CreateSyncProvider::Qrz,
                    )?
                    .is_some())
            {
                updated.pending_remote_delete = true;
            }
            if !update_qso_record(&connection, &updated)? {
                return Err(StorageError::backend("QSO disappeared during deletion"));
            }
            Ok(Some(updated))
        })
    }

    async fn restore_qso(&self, local_id: &str) -> Result<bool, StorageError> {
        self.patch_deletion(local_id, None, false, || {})
    }

    async fn get_qso(&self, local_id: &str) -> Result<Option<QsoRecord>, StorageError> {
        let connection = self.connection()?;
        let payload = query_optional::<Vec<u8>>(
            &connection,
            "SELECT record FROM qsos WHERE local_id = ?",
            &[Value::from(local_id)],
            0,
        )
        .map_err(map_sqlite_error)?;

        payload.map(|bytes| decode_qso(&bytes)).transpose()
    }

    async fn find_import_key(&self, key: &ImportKey) -> Result<Vec<QsoRecord>, StorageError> {
        let connection = self.connection()?;
        let (sql, value) = match key {
            ImportKey::External(id) => (
                "SELECT record FROM qsos WHERE external_identity = ? ORDER BY local_id LIMIT 2",
                id,
            ),
            ImportKey::Fingerprint(id) => (
                "SELECT record FROM qsos WHERE import_fingerprint = ? ORDER BY local_id LIMIT 2",
                id,
            ),
        };
        let mut statement = connection.prepare(sql).map_err(map_sqlite_error)?;
        statement
            .bind((1, value.as_str()))
            .map_err(map_sqlite_error)?;
        let mut rows = Vec::new();
        while statement.next().map_err(map_sqlite_error)? == State::Row {
            let bytes = statement.read::<Vec<u8>, _>(0).map_err(map_sqlite_error)?;
            rows.push(decode_qso(&bytes)?);
        }
        Ok(rows)
    }

    async fn list_qsos(&self, query: &QsoListQuery) -> Result<Vec<QsoRecord>, StorageError> {
        let connection = self.connection()?;
        let mut sql = String::from("SELECT record FROM qsos WHERE 1 = 1");
        let mut values = Vec::<Value>::new();

        match query.deleted_filter {
            DeletedRecordsFilter::ActiveOnly => {
                sql.push_str(" AND deleted_at_ms IS NULL");
            }
            DeletedRecordsFilter::DeletedOnly => {
                sql.push_str(" AND deleted_at_ms IS NOT NULL");
            }
            DeletedRecordsFilter::All => {}
        }

        if let Some(after) = query.after.as_ref() {
            sql.push_str(" AND utc_timestamp_ms >= ?");
            values.push(Value::Integer(
                timestamp_to_millis(Some(after)).unwrap_or(0),
            ));
        }

        if let Some(before) = query.before.as_ref() {
            sql.push_str(" AND utc_timestamp_ms <= ?");
            values.push(Value::Integer(
                timestamp_to_millis(Some(before)).unwrap_or(0),
            ));
        }

        if let Some(filter) = query.callsign_filter.as_deref() {
            let pattern = format!("%{}%", filter.trim().to_ascii_uppercase());
            sql.push_str(" AND (UPPER(station_callsign) LIKE ? OR UPPER(worked_callsign) LIKE ?)");
            values.push(Value::String(pattern.clone()));
            values.push(Value::String(pattern));
        }

        if let Some(band) = query.band_filter {
            sql.push_str(" AND band = ?");
            values.push(Value::Integer(i64::from(band as i32)));
        }

        if let Some(mode) = query.mode_filter {
            sql.push_str(" AND mode = ?");
            values.push(Value::Integer(i64::from(mode as i32)));
        }

        if let Some(session_id) = query.activation_session_id.as_deref() {
            sql.push_str(" AND activation_session_id = ?");
            values.push(Value::from(session_id));
        }
        if let Some(contest_id) = query.contest_id.as_deref() {
            sql.push_str(" AND contest_id = ?");
            values.push(Value::String(contest_id.to_string()));
        }

        match query.sort {
            QsoSortOrder::NewestFirst => {
                sql.push_str(" ORDER BY utc_timestamp_ms DESC, local_id DESC");
            }
            QsoSortOrder::OldestFirst => {
                sql.push_str(" ORDER BY utc_timestamp_ms ASC, local_id ASC");
            }
        }

        if let Some(limit) = query.limit {
            sql.push_str(" LIMIT ? OFFSET ?");
            values.push(Value::Integer(i64::from(limit)));
            values.push(Value::Integer(i64::from(query.offset)));
        } else if query.offset > 0 {
            sql.push_str(" LIMIT -1 OFFSET ?");
            values.push(Value::Integer(i64::from(query.offset)));
        }

        let mut statement =
            prepare_statement(&connection, &sql, &values).map_err(map_sqlite_error)?;
        let mut payloads = Vec::new();
        while let State::Row = statement.next().map_err(map_sqlite_error)? {
            payloads.push(statement.read::<Vec<u8>, _>(0).map_err(map_sqlite_error)?);
        }

        payloads
            .into_iter()
            .map(|payload| decode_qso(&payload))
            .collect()
    }

    async fn list_qso_history(
        &self,
        worked_callsign: &str,
        limit: u32,
    ) -> Result<QsoHistoryPage, StorageError> {
        let normalized = normalize_callsign(worked_callsign);
        if normalized.is_empty() {
            return Ok(QsoHistoryPage::default());
        }

        let connection = self.connection()?;
        let total_i64 = query_optional::<i64>(
            &connection,
            "SELECT COUNT(*) FROM qsos \
             WHERE deleted_at_ms IS NULL \
             AND UPPER(worked_callsign) = ?",
            &[Value::String(normalized.clone())],
            0,
        )
        .map_err(map_sqlite_error)?
        .unwrap_or(0);
        let total = u32::try_from(total_i64)
            .map_err(|_| StorageError::backend("history total exceeds u32"))?;

        if limit == 0 || total == 0 {
            return Ok(QsoHistoryPage {
                entries: Vec::new(),
                total,
            });
        }

        let mut statement = prepare_statement(
            &connection,
            "SELECT record FROM qsos \
             WHERE deleted_at_ms IS NULL \
             AND UPPER(worked_callsign) = ? \
             ORDER BY utc_timestamp_ms DESC, local_id DESC \
             LIMIT ?",
            &[Value::String(normalized), Value::Integer(i64::from(limit))],
        )
        .map_err(map_sqlite_error)?;
        let mut payloads = Vec::new();
        while let State::Row = statement.next().map_err(map_sqlite_error)? {
            payloads.push(statement.read::<Vec<u8>, _>(0).map_err(map_sqlite_error)?);
        }

        let entries = payloads
            .into_iter()
            .map(|payload| decode_qso(&payload))
            .collect::<Result<Vec<_>, _>>()?;

        Ok(QsoHistoryPage { entries, total })
    }

    async fn qso_counts(&self) -> Result<LogbookCounts, StorageError> {
        let connection = self.connection()?;
        let local_qso_count = query_optional::<i64>(
            &connection,
            "SELECT COUNT(*) FROM qsos WHERE deleted_at_ms IS NULL",
            &[],
            0,
        )
        .map_err(map_sqlite_error)?
        .unwrap_or(0);
        let pending_upload_count = query_optional::<i64>(
            &connection,
            "SELECT COUNT(*) FROM qsos WHERE sync_status != ? AND deleted_at_ms IS NULL",
            &[Value::Integer(i64::from(SyncStatus::Synced as i32))],
            0,
        )
        .map_err(map_sqlite_error)?
        .unwrap_or(0);

        Ok(LogbookCounts {
            local_qso_count: u32::try_from(local_qso_count)
                .map_err(|_| StorageError::backend("local_qso_count exceeds u32"))?,
            pending_upload_count: u32::try_from(pending_upload_count)
                .map_err(|_| StorageError::backend("pending_upload_count exceeds u32"))?,
        })
    }

    async fn get_sync_metadata(&self) -> Result<SyncMetadata, StorageError> {
        let connection = self.connection()?;
        let mut statement = prepare_statement(
            &connection,
            "SELECT qrz_qso_count, last_sync_ms, qrz_logbook_owner,
                    lotw_last_sync_ms, lotw_last_qsl
             FROM sync_metadata
             WHERE id = 1",
            &[],
        )
        .map_err(map_sqlite_error)?;

        match statement.next().map_err(map_sqlite_error)? {
            State::Row => Ok(SyncMetadata {
                qrz_qso_count: u32::try_from(
                    statement.read::<i64, _>(0).map_err(map_sqlite_error)?,
                )
                .map_err(|_| StorageError::backend("qrz_qso_count exceeds u32"))?,
                last_sync: millis_to_timestamp(
                    statement
                        .read::<Option<i64>, _>(1)
                        .map_err(map_sqlite_error)?,
                ),
                qrz_logbook_owner: statement
                    .read::<Option<String>, _>(2)
                    .map_err(map_sqlite_error)?,
                lotw_last_sync: millis_to_timestamp(
                    statement
                        .read::<Option<i64>, _>(3)
                        .map_err(map_sqlite_error)?,
                ),
                lotw_last_qsl: statement
                    .read::<Option<String>, _>(4)
                    .map_err(map_sqlite_error)?,
            }),
            State::Done => Ok(SyncMetadata::default()),
        }
    }

    async fn update_provider_metadata(
        &self,
        provider: CreateSyncProvider,
        metadata: &SyncMetadata,
    ) -> Result<(), StorageError> {
        let connection = self.connection()?;
        match provider {
            CreateSyncProvider::Qrz => execute_statement(
                &connection,
                "INSERT INTO sync_metadata (id, qrz_qso_count, last_sync_ms, qrz_logbook_owner)
                 VALUES (1, ?, ?, ?) ON CONFLICT(id) DO UPDATE SET
                    qrz_qso_count = excluded.qrz_qso_count, last_sync_ms = excluded.last_sync_ms,
                    qrz_logbook_owner = excluded.qrz_logbook_owner",
                &[
                    Value::Integer(i64::from(metadata.qrz_qso_count)),
                    Value::from(timestamp_to_millis(metadata.last_sync.as_ref())),
                    Value::from(metadata.qrz_logbook_owner.as_deref()),
                ],
            ),
            CreateSyncProvider::Lotw => execute_statement(
                &connection,
                "INSERT INTO sync_metadata (id, lotw_last_sync_ms, lotw_last_qsl)
                 VALUES (1, ?, ?) ON CONFLICT(id) DO UPDATE SET
                    lotw_last_sync_ms = excluded.lotw_last_sync_ms,
                    lotw_last_qsl = excluded.lotw_last_qsl",
                &[
                    Value::from(timestamp_to_millis(metadata.lotw_last_sync.as_ref())),
                    Value::from(metadata.lotw_last_qsl.as_deref()),
                ],
            ),
        }
        .map_err(map_sqlite_error)?;
        Ok(())
    }

    async fn upsert_sync_metadata(&self, metadata: &SyncMetadata) -> Result<(), StorageError> {
        let connection = self.connection()?;
        execute_statement(
            &connection,
            "INSERT INTO sync_metadata (
                id, qrz_qso_count, last_sync_ms, qrz_logbook_owner,
                lotw_last_sync_ms, lotw_last_qsl
             )
             VALUES (1, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
                qrz_qso_count = excluded.qrz_qso_count,
                last_sync_ms = excluded.last_sync_ms,
                qrz_logbook_owner = excluded.qrz_logbook_owner,
                lotw_last_sync_ms = excluded.lotw_last_sync_ms,
                lotw_last_qsl = excluded.lotw_last_qsl",
            &[
                Value::Integer(i64::from(metadata.qrz_qso_count)),
                Value::from(timestamp_to_millis(metadata.last_sync.as_ref())),
                Value::from(metadata.qrz_logbook_owner.as_deref()),
                Value::from(timestamp_to_millis(metadata.lotw_last_sync.as_ref())),
                Value::from(metadata.lotw_last_qsl.as_deref()),
            ],
        )
        .map_err(map_sqlite_error)?;

        Ok(())
    }

    async fn purge_deleted_qsos(
        &self,
        local_ids: &[String],
        older_than_ms: Option<i64>,
    ) -> Result<u32, StorageError> {
        let connection = self.connection()?;
        upload_transaction(&connection, || {
            let mut total_purged: u32 = 0;

            let chunks = if local_ids.is_empty() {
                vec![&[][..]]
            } else {
                local_ids.chunks(500).collect()
            };
            for chunk in chunks {
                let mut check_sql = String::from("SELECT EXISTS(SELECT 1 FROM qsos WHERE deleted_at_ms IS NOT NULL AND EXISTS(SELECT 1 FROM qso_upload_claims c WHERE c.local_id=qsos.local_id)");
                let mut check_values = Vec::new();
                if let Some(cutoff) = older_than_ms {
                    check_sql.push_str(" AND deleted_at_ms<=?");
                    check_values.push(Value::Integer(cutoff));
                }
                if !chunk.is_empty() {
                    let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                    check_sql.push_str(" AND local_id IN (");
                    check_sql.push_str(&placeholders);
                    check_sql.push(')');
                    check_values.extend(chunk.iter().map(|id| Value::from(id.as_str())));
                }
                check_sql.push(')');
                if query_optional::<i64>(&connection, &check_sql, &check_values, 0)
                    .map_err(map_sqlite_error)?
                    .unwrap_or(1)
                    != 0
                {
                    return Err(StorageError::backend(
                        "Resolve the QSO upload before removing it",
                    ));
                }
            }

            let attempt_chunks = if local_ids.is_empty() {
                vec![&[][..]]
            } else {
                local_ids.chunks(500).collect()
            };
            for chunk in attempt_chunks {
                let mut sql = String::from("SELECT EXISTS(SELECT 1 FROM qsos WHERE deleted_at_ms IS NOT NULL AND EXISTS(SELECT 1 FROM qso_qrz_delete_attempts a WHERE a.local_id=qsos.local_id)");
                let mut values = Vec::new();
                if let Some(cutoff) = older_than_ms {
                    sql.push_str(" AND deleted_at_ms<=?");
                    values.push(Value::Integer(cutoff));
                }
                if !chunk.is_empty() {
                    let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                    sql.push_str(" AND local_id IN (");
                    sql.push_str(&placeholders);
                    sql.push(')');
                    values.extend(chunk.iter().map(|id| Value::from(id.as_str())));
                }
                sql.push(')');
                if query_optional::<i64>(&connection, &sql, &values, 0)
                    .map_err(map_sqlite_error)?
                    .unwrap_or(1)
                    != 0
                {
                    return Err(StorageError::backend("QRZ deletion status is unknown"));
                }
            }

            if local_ids.is_empty() {
                // Purge all soft-deleted rows, optionally filtered by age.
                let mut sql = String::from("DELETE FROM qsos WHERE deleted_at_ms IS NOT NULL");
                let mut values: Vec<Value> = Vec::new();
                if let Some(cutoff) = older_than_ms {
                    sql.push_str(" AND deleted_at_ms <= ?");
                    values.push(Value::Integer(cutoff));
                }
                let audit_sql = sql.replacen("DELETE FROM qsos", "UPDATE qso_upload_reconciliations SET qrz_logid=NULL WHERE local_id IN (SELECT local_id FROM qsos", 1) + ")";
                execute_statement(&connection, &audit_sql, &values).map_err(map_sqlite_error)?;
                let rows =
                    execute_statement(&connection, &sql, &values).map_err(map_sqlite_error)?;
                total_purged = u32::try_from(rows).unwrap_or(u32::MAX);
            } else {
                // Chunk the IN list to avoid hitting SQLite parameter limits.
                const CHUNK_SIZE: usize = 500;
                for chunk in local_ids.chunks(CHUNK_SIZE) {
                    let placeholders: String =
                        chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                    let mut sql = format!(
                    "DELETE FROM qsos WHERE deleted_at_ms IS NOT NULL AND local_id IN ({placeholders})"
                );
                    let mut values: Vec<Value> =
                        chunk.iter().map(|id| Value::from(id.as_str())).collect();
                    if let Some(cutoff) = older_than_ms {
                        sql.push_str(" AND deleted_at_ms <= ?");
                        values.push(Value::Integer(cutoff));
                    }
                    let audit_sql = sql.replacen("DELETE FROM qsos", "UPDATE qso_upload_reconciliations SET qrz_logid=NULL WHERE local_id IN (SELECT local_id FROM qsos", 1) + ")";
                    execute_statement(&connection, &audit_sql, &values)
                        .map_err(map_sqlite_error)?;
                    let rows =
                        execute_statement(&connection, &sql, &values).map_err(map_sqlite_error)?;
                    total_purged =
                        total_purged.saturating_add(u32::try_from(rows).unwrap_or(u32::MAX));
                }
            }

            Ok(total_purged)
        })
    }

    async fn purge_deleted_qso_if_unchanged(
        &self,
        expected: &QsoRecord,
    ) -> Result<bool, StorageError> {
        let connection = self.connection()?;
        upload_transaction(&connection, || {
            let Some(bytes) = query_optional::<Vec<u8>>(
                &connection,
                "SELECT record FROM qsos WHERE local_id=?",
                &[Value::from(expected.local_id.as_str())],
                0,
            )
            .map_err(map_sqlite_error)?
            else {
                return Ok(false);
            };
            let current = decode_qso(&bytes)?;
            if current.deleted_at.is_none()
                || !qsoripper_core::domain::qso::qso_semantically_equal(&current, expected)
            {
                return Ok(false);
            }
            ensure_no_qrz_delete_attempt(&connection, &expected.local_id)?;
            if query_optional::<i64>(
                &connection,
                "SELECT EXISTS(SELECT 1 FROM qso_upload_claims WHERE local_id=?)",
                &[Value::from(expected.local_id.as_str())],
                0,
            )
            .map_err(map_sqlite_error)?
            .unwrap_or(1)
                != 0
            {
                return Err(StorageError::backend(
                    "Resolve the QSO synchronization before removing it",
                ));
            }
            execute_statement(
                &connection,
                "UPDATE qso_upload_reconciliations SET qrz_logid=NULL WHERE local_id=?",
                &[Value::from(expected.local_id.as_str())],
            )
            .map_err(map_sqlite_error)?;
            Ok(execute_statement(
                &connection,
                "DELETE FROM qsos WHERE local_id=?",
                &[Value::from(expected.local_id.as_str())],
            )
            .map_err(map_sqlite_error)?
                > 0)
        })
    }
}

#[tonic::async_trait]
impl LookupSnapshotStore for SqliteStorage {
    async fn get_lookup_snapshot(
        &self,
        callsign: &str,
    ) -> Result<Option<LookupSnapshot>, StorageError> {
        let connection = self.connection()?;
        let mut statement = prepare_statement(
            &connection,
            "SELECT callsign, result, stored_at_ms, expires_at_ms
             FROM lookup_snapshots
             WHERE callsign = ?",
            &[Value::from(normalize_callsign(callsign))],
        )
        .map_err(map_sqlite_error)?;

        match statement.next().map_err(map_sqlite_error)? {
            State::Row => {
                let payload = statement.read::<Vec<u8>, _>(1).map_err(map_sqlite_error)?;
                let result = LookupResult::decode(payload.as_slice())
                    .map_err(|err| StorageError::CorruptData(err.to_string()))?;

                Ok(Some(LookupSnapshot {
                    callsign: statement.read::<String, _>(0).map_err(map_sqlite_error)?,
                    result,
                    stored_at: millis_to_timestamp(
                        statement
                            .read::<Option<i64>, _>(2)
                            .map_err(map_sqlite_error)?,
                    )
                    .unwrap_or_default(),
                    expires_at: millis_to_timestamp(
                        statement
                            .read::<Option<i64>, _>(3)
                            .map_err(map_sqlite_error)?,
                    ),
                }))
            }
            State::Done => Ok(None),
        }
    }

    async fn upsert_lookup_snapshot(&self, snapshot: &LookupSnapshot) -> Result<(), StorageError> {
        let connection = self.connection()?;
        let normalized_callsign = normalize_callsign(&snapshot.callsign);
        let encoded = encode_message(&snapshot.result);

        execute_statement(
            &connection,
            "INSERT INTO lookup_snapshots (callsign, result, stored_at_ms, expires_at_ms)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(callsign) DO UPDATE SET
                result = excluded.result,
                stored_at_ms = excluded.stored_at_ms,
                expires_at_ms = excluded.expires_at_ms",
            &[
                Value::from(normalized_callsign.as_str()),
                Value::Binary(encoded),
                Value::from(timestamp_to_millis(Some(&snapshot.stored_at))),
                Value::from(timestamp_to_millis(snapshot.expires_at.as_ref())),
            ],
        )
        .map_err(map_sqlite_error)?;

        Ok(())
    }

    async fn delete_lookup_snapshot(&self, callsign: &str) -> Result<bool, StorageError> {
        let connection = self.connection()?;
        let rows = execute_statement(
            &connection,
            "DELETE FROM lookup_snapshots WHERE callsign = ?",
            &[Value::from(normalize_callsign(callsign))],
        )
        .map_err(map_sqlite_error)?;

        Ok(rows > 0)
    }
}

fn update_qso_record(
    connection: &ConnectionThreadSafe,
    qso: &QsoRecord,
) -> Result<bool, StorageError> {
    let encoded = encode_message(qso);
    let rows = execute_statement(
        connection,
        "UPDATE qsos
         SET qrz_logid = ?,
             qrz_bookid = ?,
             station_callsign = ?,
             worked_callsign = ?,
             utc_timestamp_ms = ?,
             band = ?,
             mode = ?,
             contest_id = ?,
             created_at_ms = ?,
             updated_at_ms = ?,
             sync_status = ?,
             record = ?,
             deleted_at_ms = ?,
             pending_remote_delete = ?,
             external_identity = ?,
             import_fingerprint = ?,
             activation_session_id = ?
         WHERE local_id = ?",
        &[
            Value::from(qso.qrz_logid.as_deref()),
            Value::from(qso.qrz_bookid.as_deref()),
            Value::from(qso.station_callsign.as_str()),
            Value::from(qso.worked_callsign.as_str()),
            Value::from(timestamp_to_millis(qso.utc_timestamp.as_ref())),
            Value::Integer(i64::from(qso.band)),
            Value::Integer(i64::from(qso.mode)),
            Value::from(qso.contest_id.as_deref()),
            Value::from(timestamp_to_millis(qso.created_at.as_ref())),
            Value::from(timestamp_to_millis(qso.updated_at.as_ref())),
            Value::Integer(i64::from(qso.sync_status)),
            Value::Binary(encoded),
            Value::from(timestamp_to_millis(qso.deleted_at.as_ref())),
            Value::Integer(i64::from(qso.pending_remote_delete)),
            external_identity(qso),
            import_fingerprint(qso),
            Value::from(qso.activation_session_id.as_deref()),
            Value::from(qso.local_id.as_str()),
        ],
    )
    .map_err(map_sqlite_error)?;

    Ok(rows > 0)
}

fn with_immediate_transaction<T>(
    connection: &ConnectionThreadSafe,
    action: impl FnOnce() -> Result<T, StorageError>,
) -> Result<T, StorageError> {
    execute_statement(connection, "BEGIN IMMEDIATE", &[]).map_err(map_sqlite_error)?;
    match action() {
        Ok(value) => match execute_statement(connection, "COMMIT", &[]) {
            Ok(_) => Ok(value),
            Err(error) => {
                let _ = execute_statement(connection, "ROLLBACK", &[]);
                Err(map_sqlite_error(error))
            }
        },
        Err(error) => {
            let _ = execute_statement(connection, "ROLLBACK", &[]);
            Err(error)
        }
    }
}

fn update_qso_record_if_unchanged(
    connection: &ConnectionThreadSafe,
    expected: &QsoRecord,
    replacement: &QsoRecord,
) -> Result<bool, StorageError> {
    execute_statement(connection, "BEGIN IMMEDIATE", &[]).map_err(map_sqlite_error)?;
    let result = (|| {
        ensure_no_qrz_delete_attempt(connection, &expected.local_id)?;
        let payload = query_optional::<Vec<u8>>(
            connection,
            "SELECT record FROM qsos WHERE local_id = ?",
            &[Value::from(expected.local_id.as_str())],
            0,
        )
        .map_err(map_sqlite_error)?;
        let Some(payload) = payload else {
            return Ok(false);
        };
        if !qsoripper_core::domain::qso::qso_semantically_equal(&decode_qso(&payload)?, expected) {
            return Ok(false);
        }

        update_qso_record(connection, replacement)
    })();

    match result {
        Ok(updated) => match execute_statement(connection, "COMMIT", &[]) {
            Ok(_) => Ok(updated),
            Err(error) => {
                let _ = execute_statement(connection, "ROLLBACK", &[]);
                Err(map_sqlite_error(error))
            }
        },
        Err(error) => {
            let _ = execute_statement(connection, "ROLLBACK", &[]);
            Err(error)
        }
    }
}

fn encode_message<T: Message>(message: &T) -> Vec<u8> {
    message.encode_to_vec()
}

fn decode_qso(payload: &[u8]) -> Result<QsoRecord, StorageError> {
    let mut qso =
        QsoRecord::decode(payload).map_err(|err| StorageError::CorruptData(err.to_string()))?;
    // Upgrade old records on read. The next write persists the dedicated fields.
    qsoripper_core::domain::activity::normalize(&mut qso);
    Ok(qso)
}

fn prepare_statement<'a>(
    connection: &'a ConnectionThreadSafe,
    sql: &str,
    values: &[Value],
) -> Result<Statement<'a>, sqlite::Error> {
    let mut statement = connection.prepare(sql)?;
    if !values.is_empty() {
        statement.bind(values)?;
    }

    Ok(statement)
}

fn execute_statement(
    connection: &ConnectionThreadSafe,
    sql: &str,
    values: &[Value],
) -> Result<usize, sqlite::Error> {
    let mut statement = prepare_statement(connection, sql, values)?;
    while let State::Row = statement.next()? {}
    Ok(connection.change_count())
}

fn query_optional<T>(
    connection: &ConnectionThreadSafe,
    sql: &str,
    values: &[Value],
    column_index: usize,
) -> Result<Option<T>, sqlite::Error>
where
    T: ReadableWithIndex,
{
    let mut statement = prepare_statement(connection, sql, values)?;
    match statement.next()? {
        State::Row => statement.read::<T, _>(column_index).map(Some),
        State::Done => Ok(None),
    }
}

fn map_insert_error(error: sqlite::Error, local_id: &str) -> StorageError {
    if error.message.as_deref() == Some("QSO external identity conflict") {
        return map_sqlite_error(error);
    }
    match error.code {
        Some(code)
            if code == isize::try_from(sqlite::ffi::SQLITE_CONSTRAINT).unwrap_or_default() =>
        {
            StorageError::duplicate("qso", local_id)
        }
        _ => map_sqlite_error(error),
    }
}

fn map_sqlite_error(error: sqlite::Error) -> StorageError {
    if error.message.as_deref() == Some("QSO external identity conflict") {
        return StorageError::duplicate("external identity", "reserved");
    }
    let message = match (error.code, error.message) {
        (Some(code), Some(message)) => format!("{message} (code {code})"),
        (Some(code), None) => format!("an SQLite error (code {code})"),
        (None, Some(message)) => message,
        (None, None) => "an SQLite error".to_string(),
    };

    StorageError::backend(message)
}

fn timestamp_to_millis(timestamp: Option<&prost_types::Timestamp>) -> Option<i64> {
    timestamp.map(|value| {
        value
            .seconds
            .saturating_mul(1_000)
            .saturating_add(i64::from(value.nanos) / 1_000_000)
    })
}

fn millis_to_timestamp(millis: Option<i64>) -> Option<prost_types::Timestamp> {
    millis.map(|value| prost_types::Timestamp {
        seconds: value.div_euclid(1_000),
        nanos: i32::try_from(value.rem_euclid(1_000) * 1_000_000).unwrap_or(0),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
mod tests {
    use super::{encode_message, SqliteStorageBuilder};
    use prost_types::Timestamp;
    use qsoripper_core::application::logbook::LogbookEngine;
    use qsoripper_core::domain::qso::QsoRecordBuilder;
    use qsoripper_core::proto::qsoripper::domain::{
        Band, LookupResult, LookupState, Mode, SyncStatus,
    };
    use qsoripper_core::storage::{
        EngineStorage, LookupSnapshot, LookupSnapshotStore, QsoListQuery,
    };
    use sqlite::{Connection, State, Value};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "the test checks both outcomes of the same storage race"
    )]
    async fn create_and_reject_race_uses_one_durable_winner() {
        use qsoripper_core::storage::{CreateOnceResult, CreateOperation};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("journal.db");
        let first = SqliteStorageBuilder::new().path(&path).build().unwrap();
        let second = SqliteStorageBuilder::new().path(&path).build().unwrap();
        let identity = first.logbook().logbook_identity().await.unwrap();
        for rejected_first in [true, false] {
            let id = if rejected_first { "rejected" } else { "saved" };
            let mut qso = QsoRecordBuilder::new("K7TST", "K1ABC").build();
            qso.local_id = id.to_string();
            let operation = CreateOperation {
                operation_id: id.into(),
                request_digest: vec![1, 2, 3],
                local_id: id.into(),
                qrz_sync_state: 0,
                lotw_sync_state: 0,
                qrz_logid: None,
            };
            assert!(first
                .logbook()
                .get_create_operation(id)
                .await
                .unwrap()
                .is_none());
            assert!(second
                .logbook()
                .get_create_operation(id)
                .await
                .unwrap()
                .is_none());
            let (winner, loser) = if rejected_first {
                (
                    first
                        .logbook()
                        .reject_qso_once(&identity, &operation)
                        .await
                        .unwrap(),
                    second
                        .logbook()
                        .create_qso_once(&identity, &operation, &qso)
                        .await
                        .unwrap(),
                )
            } else {
                (
                    first
                        .logbook()
                        .create_qso_once(&identity, &operation, &qso)
                        .await
                        .unwrap(),
                    second
                        .logbook()
                        .reject_qso_once(&identity, &operation)
                        .await
                        .unwrap(),
                )
            };
            let CreateOnceResult::Inserted(winner) = winner else {
                panic!("missing winner")
            };
            assert_eq!(loser, CreateOnceResult::Replayed(winner.clone()));
            assert_eq!(winner.local_id.is_empty(), rejected_first);
            assert_eq!(
                second.logbook().get_qso(id).await.unwrap().is_none(),
                rejected_first
            );
            let mut changed = operation.clone();
            changed.request_digest.push(4);
            assert_eq!(
                second
                    .logbook()
                    .reject_qso_once(&identity, &changed)
                    .await
                    .unwrap(),
                CreateOnceResult::DifferentRequest
            );
            assert_eq!(
                second
                    .logbook()
                    .reject_qso_once("wrong", &operation)
                    .await
                    .unwrap(),
                CreateOnceResult::WrongLogbook
            );
        }
        drop(first);
        drop(second);
        let reopened = SqliteStorageBuilder::new().path(&path).build().unwrap();
        assert!(reopened
            .logbook()
            .get_create_operation("rejected")
            .await
            .unwrap()
            .unwrap()
            .local_id
            .is_empty());
        assert!(reopened
            .logbook()
            .get_qso("rejected")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn protected_update_preserves_legacy_nan_in_sqlite() {
        use qsoripper_core::proto::qsoripper::domain::StationSnapshot;
        let storage: Arc<dyn EngineStorage> =
            Arc::new(SqliteStorageBuilder::new().in_memory().build().unwrap());
        let engine = LogbookEngine::new(storage.clone());
        let mut original = QsoRecordBuilder::new("K7TST", "K1ABC")
            .band(Band::Band20m)
            .mode(Mode::Cw)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        original.worked_longitude = Some(f64::NAN);
        original.station_snapshot = Some(StationSnapshot {
            altitude_meters: Some(f64::NAN),
            ..Default::default()
        });
        storage.logbook().insert_qso(&original).await.unwrap();
        let mut edited = original.clone();
        edited.comment = Some("safe edit".into());
        let updated = engine.merge_qso_update(original, edited).await.unwrap();
        assert_eq!(updated.comment.as_deref(), Some("safe edit"));
        assert!(updated.worked_longitude.is_some_and(f64::is_nan));
        assert!(updated
            .station_snapshot
            .and_then(|s| s.altitude_meters)
            .is_some_and(f64::is_nan));
    }

    #[tokio::test]
    async fn protected_update_merges_disjoint_sqlite_edits() {
        let storage: Arc<dyn EngineStorage> =
            Arc::new(SqliteStorageBuilder::new().in_memory().build().unwrap());
        let engine = LogbookEngine::new(storage);
        let base = engine
            .log_qso(
                QsoRecordBuilder::new("K7TST", "K1ABC")
                    .band(Band::Band20m)
                    .mode(Mode::Cw)
                    .timestamp(Timestamp {
                        seconds: 1_700_000_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();
        let mut first = base.clone();
        first.worked_grid = Some("FN31".into());
        engine.merge_qso_update(base.clone(), first).await.unwrap();
        let mut second = base.clone();
        second.comment = Some("note".into());
        let result = engine.merge_qso_update(base, second).await.unwrap();
        assert_eq!(result.worked_grid.as_deref(), Some("FN31"));
        assert_eq!(result.comment.as_deref(), Some("note"));
    }

    #[tokio::test]
    async fn sqlite_storage_round_trips_qsos_through_logbook_engine() {
        let storage: Arc<dyn EngineStorage> =
            Arc::new(SqliteStorageBuilder::new().in_memory().build().unwrap());
        let engine = LogbookEngine::new(storage);
        let qso = QsoRecordBuilder::new("W1AW", "K7ABC")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();

        let stored = engine.log_qso(qso).await.unwrap();
        let loaded = engine.get_qso(&stored.local_id).await.unwrap();

        assert_eq!(loaded.local_id, stored.local_id);
        assert_eq!(loaded.worked_callsign, "K7ABC");
        assert!(loaded.created_at.is_some());
        assert!(loaded.updated_at.is_some());
    }

    #[tokio::test]
    async fn sqlite_storage_patches_qrz_metadata_without_replacing_current_row() {
        let storage = SqliteStorageBuilder::new().in_memory().build().unwrap();
        let mut qso = QsoRecordBuilder::new("W1AW", "K7PATCH")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        qso.notes = Some("operator edit".into());
        qso.sync_status = SyncStatus::Modified as i32;
        qso.updated_at = Some(Timestamp {
            seconds: 1_700_000_010,
            nanos: 0,
        });

        let logbook = storage.logbook();
        logbook.insert_qso(&qso).await.unwrap();
        let patched = logbook
            .update_qrz_sync_metadata(
                &qso.local_id,
                Some(&Timestamp {
                    seconds: 1_700_000_000,
                    nanos: 0,
                }),
                "QRZ-PATCH",
            )
            .await
            .unwrap()
            .unwrap_or_else(|| panic!("patched qso"));

        assert_eq!(patched.notes.as_deref(), Some("operator edit"));
        assert_eq!(patched.qrz_logid.as_deref(), Some("QRZ-PATCH"));
        assert_eq!(patched.sync_status, SyncStatus::Modified as i32);

        let reloaded = logbook.get_qso(&qso.local_id).await.unwrap().unwrap();
        assert_eq!(reloaded.notes.as_deref(), Some("operator edit"));
        assert_eq!(reloaded.qrz_logid.as_deref(), Some("QRZ-PATCH"));
        assert_eq!(reloaded.sync_status, SyncStatus::Modified as i32);
    }

    #[tokio::test]
    async fn qrz_patch_preserves_edit_from_another_connection_during_patch() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("log.db");
        let storage = SqliteStorageBuilder::new().path(&path).build().unwrap();
        let other = SqliteStorageBuilder::new().path(&path).build().unwrap();
        let mut qso = QsoRecordBuilder::new("W1AW", "K7RACE")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        qso.updated_at = Some(Timestamp {
            seconds: 1_700_000_000,
            nanos: 0,
        });
        storage.logbook().insert_qso(&qso).await.unwrap();
        let mut edit = qso.clone();
        edit.notes = Some("concurrent edit".into());
        edit.updated_at = Some(Timestamp {
            seconds: 1_700_000_001,
            nanos: 0,
        });
        let patched = storage
            .patch_qrz_metadata(&qso.local_id, qso.updated_at.as_ref(), "QRZ-1", || {
                let connection = other.connection().unwrap();
                assert!(super::update_qso_record(&connection, &edit).unwrap());
            })
            .unwrap()
            .unwrap();
        assert_eq!(patched.notes.as_deref(), Some("concurrent edit"));
        assert_eq!(patched.qrz_logid.as_deref(), Some("QRZ-1"));
        assert_eq!(patched.sync_status, SyncStatus::Modified as i32);
        assert_eq!(
            storage
                .logbook()
                .get_qso(&qso.local_id)
                .await
                .unwrap()
                .unwrap(),
            patched
        );
    }

    #[tokio::test]
    async fn deletion_patch_serializes_other_connections() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("log.db");
        let storage = SqliteStorageBuilder::new().path(&path).build().unwrap();
        let other = SqliteStorageBuilder::new()
            .path(&path)
            .busy_timeout(std::time::Duration::ZERO)
            .build()
            .unwrap();
        for delete in [true, false] {
            let mut qso = QsoRecordBuilder::new("W1AW", "K7DELETE")
                .band(Band::Band20m)
                .mode(Mode::Ft8)
                .timestamp(Timestamp {
                    seconds: 1_700_000_000,
                    nanos: 0,
                })
                .build();
            qso.deleted_at = (!delete).then_some(Timestamp {
                seconds: 1_700_000_001,
                nanos: 0,
            });
            storage.logbook().insert_qso(&qso).await.unwrap();
            let mut edit = qso.clone();
            edit.notes = Some("concurrent edit".into());
            let deleted_at = delete.then_some(Timestamp {
                seconds: 1_700_000_002,
                nanos: 0,
            });
            assert!(storage
                .patch_deletion(&qso.local_id, deleted_at, delete, || {
                    let connection = other.connection().unwrap();
                    assert!(super::update_qso_record(&connection, &edit).is_err());
                })
                .unwrap());
            assert!(!other
                .logbook()
                .update_qso_if_unchanged(&qso, &edit)
                .await
                .unwrap());
            let saved = storage
                .logbook()
                .get_qso(&qso.local_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(saved.deleted_at, deleted_at);
            assert_eq!(saved.pending_remote_delete, delete);
            storage.logbook().delete_qso(&qso.local_id).await.unwrap();
        }
    }

    #[tokio::test]
    async fn sqlite_storage_conditional_update_rejects_stale_snapshot() {
        let storage = SqliteStorageBuilder::new().in_memory().build().unwrap();
        let mut original = QsoRecordBuilder::new("W1AW", "K7CAS")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        original.extra_fields.insert("APP_A".into(), "one".into());
        original.extra_fields.insert("APP_B".into(), "two".into());
        original.extra_fields.insert("APP_C".into(), "three".into());
        let logbook = storage.logbook();
        logbook.insert_qso(&original).await.unwrap();
        let mut current = original.clone();
        current.notes = Some("operator edit".into());
        logbook.update_qso(&current).await.unwrap();

        let mut stale_replacement = original.clone();
        stale_replacement.notes = Some("stale sync value".into());
        assert!(!logbook
            .update_qso_if_unchanged(&original, &stale_replacement)
            .await
            .unwrap());
        let saved = logbook.get_qso(&original.local_id).await.unwrap().unwrap();
        assert_eq!(saved.notes.as_deref(), Some("operator edit"));
    }

    #[tokio::test]
    async fn sqlite_storage_conditional_update_compares_map_fields_semantically() {
        let storage = SqliteStorageBuilder::new().in_memory().build().unwrap();
        let mut persisted = QsoRecordBuilder::new("W1AW", "K7MAP")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        for index in 0..16 {
            persisted
                .extra_fields
                .insert(format!("APP_FIELD_{index}"), format!("value-{index}"));
        }
        let logbook = storage.logbook();
        logbook.insert_qso(&persisted).await.unwrap();

        let mut expected = persisted.clone();
        for _ in 0..100 {
            expected.extra_fields = persisted
                .extra_fields
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            if encode_message(&expected) != encode_message(&persisted) {
                break;
            }
        }
        assert_eq!(expected, persisted);
        assert_ne!(
            encode_message(&expected),
            encode_message(&persisted),
            "test requires different protobuf map encodings"
        );

        let mut replacement = expected.clone();
        replacement.worked_grid = Some("FN31".into());
        assert!(logbook
            .update_qso_if_unchanged(&expected, &replacement)
            .await
            .unwrap());

        let saved = logbook.get_qso(&persisted.local_id).await.unwrap().unwrap();
        assert_eq!(saved.worked_grid.as_deref(), Some("FN31"));
        assert_eq!(saved.extra_fields, persisted.extra_fields);
    }

    #[tokio::test]
    async fn sqlite_storage_lists_qsos_with_filters() {
        let storage: Arc<dyn EngineStorage> =
            Arc::new(SqliteStorageBuilder::new().in_memory().build().unwrap());
        let engine = LogbookEngine::new(storage);

        let first = QsoRecordBuilder::new("W1AW", "K7ONE")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .contest("CQ-WW")
            .build();
        let second = QsoRecordBuilder::new("W1AW", "K7TWO")
            .band(Band::Band40m)
            .mode(Mode::Cw)
            .timestamp(Timestamp {
                seconds: 1_700_000_100,
                nanos: 0,
            })
            .build();

        let _ = engine.log_qso(first).await.unwrap();
        let _ = engine.log_qso(second).await.unwrap();

        let listed = engine
            .list_qsos(&QsoListQuery {
                contest_id: Some("CQ-WW".into()),
                ..QsoListQuery::default()
            })
            .await
            .unwrap();

        assert_eq!(listed.len(), 1);
        assert_eq!(
            listed.first().map(|record| record.worked_callsign.as_str()),
            Some("K7ONE")
        );
    }

    #[tokio::test]
    async fn sqlite_storage_persists_lookup_snapshots() {
        let storage = SqliteStorageBuilder::new().in_memory().build().unwrap();
        let snapshot = LookupSnapshot {
            callsign: "w1aw".into(),
            result: LookupResult {
                state: LookupState::Found as i32,
                queried_callsign: "W1AW".into(),
                ..LookupResult::default()
            },
            stored_at: Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            },
            expires_at: None,
        };

        storage.upsert_lookup_snapshot(&snapshot).await.unwrap();
        let loaded = storage.get_lookup_snapshot("W1AW").await.unwrap();

        let Some(loaded) = loaded else {
            panic!("Expected persisted lookup snapshot to exist");
        };

        assert_eq!(loaded.callsign, "W1AW");
        assert_eq!(loaded.result.state, LookupState::Found as i32);
    }

    #[test]
    fn sqlite_storage_builder_migrates_legacy_qsos_schema() {
        let path = unique_temp_db_path("legacy-schema");
        let legacy_connection = Connection::open_thread_safe(&path).unwrap();
        legacy_connection
            .execute(crate::migrations::INITIAL_SCHEMA)
            .unwrap();
        drop(legacy_connection);

        let storage = SqliteStorageBuilder::new().path(&path).build().unwrap();
        drop(storage);

        let migrated_connection = Connection::open_thread_safe(&path).unwrap();
        let columns = load_qso_columns(&migrated_connection);

        assert!(columns.iter().any(|column| column == "deleted_at_ms"));
        assert!(columns
            .iter()
            .any(|column| column == "pending_remote_delete"));

        drop(migrated_connection);
        cleanup_sqlite_files(&path);
    }

    #[test]
    fn timestamp_to_millis_saturates_positive_overflow() {
        let value = super::timestamp_to_millis(Some(&Timestamp {
            seconds: i64::MAX,
            nanos: 999_999_999,
        }));

        assert_eq!(value, Some(i64::MAX));
    }

    #[test]
    fn timestamp_to_millis_saturates_negative_overflow() {
        let value = super::timestamp_to_millis(Some(&Timestamp {
            seconds: i64::MIN,
            nanos: -999_999_999,
        }));

        assert_eq!(value, Some(i64::MIN));
    }

    fn load_qso_columns(connection: &sqlite::ConnectionThreadSafe) -> Vec<String> {
        let mut statement = connection.prepare("PRAGMA table_info(qsos);").unwrap();
        let mut columns = Vec::new();
        while let sqlite::State::Row = statement.next().unwrap() {
            columns.push(statement.read::<String, _>(1).unwrap());
        }

        columns
    }

    fn unique_temp_db_path(prefix: &str) -> PathBuf {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "qsoripper-storage-sqlite-{prefix}-{}-{suffix}.db",
            std::process::id()
        ))
    }

    fn cleanup_sqlite_files(path: &PathBuf) {
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(path.with_extension("db-shm"));
        let _ = fs::remove_file(path.with_extension("db-wal"));
    }

    #[tokio::test]
    async fn sqlite_purge_removes_only_soft_deleted_rows() {
        let storage: Arc<dyn EngineStorage> =
            Arc::new(SqliteStorageBuilder::new().in_memory().build().unwrap());
        let engine = LogbookEngine::new(storage.clone());

        let active = engine
            .log_qso(
                QsoRecordBuilder::new("W1AW", "K7ACT")
                    .band(Band::Band20m)
                    .mode(Mode::Ft8)
                    .timestamp(Timestamp {
                        seconds: 1_700_000_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();
        let deleted = engine
            .log_qso(
                QsoRecordBuilder::new("W1AW", "K7DEL")
                    .band(Band::Band40m)
                    .mode(Mode::Cw)
                    .timestamp(Timestamp {
                        seconds: 1_700_001_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();
        engine.delete_qso(&deleted.local_id, false).await.unwrap();

        let purged = storage
            .logbook()
            .purge_deleted_qsos(&[], None)
            .await
            .unwrap();
        assert_eq!(purged, 1);

        assert!(storage
            .logbook()
            .get_qso(&active.local_id)
            .await
            .unwrap()
            .is_some());
        assert!(storage
            .logbook()
            .get_qso(&deleted.local_id)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn sqlite_purge_filters_by_local_ids() {
        let storage: Arc<dyn EngineStorage> =
            Arc::new(SqliteStorageBuilder::new().in_memory().build().unwrap());
        let engine = LogbookEngine::new(storage.clone());

        let d1 = engine
            .log_qso(
                QsoRecordBuilder::new("W1AW", "K7D1")
                    .band(Band::Band20m)
                    .mode(Mode::Ft8)
                    .timestamp(Timestamp {
                        seconds: 1_700_000_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();
        let d2 = engine
            .log_qso(
                QsoRecordBuilder::new("W1AW", "K7D2")
                    .band(Band::Band40m)
                    .mode(Mode::Cw)
                    .timestamp(Timestamp {
                        seconds: 1_700_001_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();
        engine.delete_qso(&d1.local_id, false).await.unwrap();
        engine.delete_qso(&d2.local_id, false).await.unwrap();

        let purged = storage
            .logbook()
            .purge_deleted_qsos(&[d1.local_id.clone()], None)
            .await
            .unwrap();
        assert_eq!(purged, 1);

        assert!(storage
            .logbook()
            .get_qso(&d2.local_id)
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn sqlite_purge_filters_by_older_than() {
        let storage: Arc<dyn EngineStorage> =
            Arc::new(SqliteStorageBuilder::new().in_memory().build().unwrap());
        let engine = LogbookEngine::new(storage.clone());
        let logbook = storage.logbook();

        let q1 = engine
            .log_qso(
                QsoRecordBuilder::new("W1AW", "K7OLD")
                    .band(Band::Band20m)
                    .mode(Mode::Ft8)
                    .timestamp(Timestamp {
                        seconds: 1_700_000_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();
        let q2 = engine
            .log_qso(
                QsoRecordBuilder::new("W1AW", "K7NEW")
                    .band(Band::Band40m)
                    .mode(Mode::Cw)
                    .timestamp(Timestamp {
                        seconds: 1_700_001_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();

        logbook
            .soft_delete_qso(&q1.local_id, 1000, false)
            .await
            .unwrap();
        logbook
            .soft_delete_qso(&q2.local_id, 5000, false)
            .await
            .unwrap();

        let purged = logbook.purge_deleted_qsos(&[], Some(3000)).await.unwrap();
        assert_eq!(purged, 1);

        assert!(logbook.get_qso(&q1.local_id).await.unwrap().is_none());
        assert!(logbook.get_qso(&q2.local_id).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn sqlite_purge_no_match_returns_zero() {
        let storage: Arc<dyn EngineStorage> =
            Arc::new(SqliteStorageBuilder::new().in_memory().build().unwrap());
        let purged = storage
            .logbook()
            .purge_deleted_qsos(&[], None)
            .await
            .unwrap();
        assert_eq!(purged, 0);
    }

    #[tokio::test]
    async fn sqlite_storage_round_trips_cw_decode_rx_wpm() {
        let storage: Arc<dyn EngineStorage> =
            Arc::new(SqliteStorageBuilder::new().in_memory().build().unwrap());
        let engine = LogbookEngine::new(storage);
        let mut qso = QsoRecordBuilder::new("W1AW", "K7ABC")
            .band(Band::Band40m)
            .mode(Mode::Cw)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        qso.cw_decode_rx_wpm = Some(28);

        let stored = engine.log_qso(qso).await.unwrap();
        let loaded = engine.get_qso(&stored.local_id).await.unwrap();

        assert_eq!(loaded.cw_decode_rx_wpm, Some(28));
    }

    #[tokio::test]
    async fn sqlite_storage_round_trips_no_cw_decode_rx_wpm() {
        let storage: Arc<dyn EngineStorage> =
            Arc::new(SqliteStorageBuilder::new().in_memory().build().unwrap());
        let engine = LogbookEngine::new(storage);
        let qso = QsoRecordBuilder::new("W1AW", "K7ABC")
            .band(Band::Band20m)
            .mode(Mode::Ssb)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();

        let stored = engine.log_qso(qso).await.unwrap();
        let loaded = engine.get_qso(&stored.local_id).await.unwrap();

        assert_eq!(loaded.cw_decode_rx_wpm, None);
    }

    #[tokio::test]
    async fn sqlite_storage_history_exact_match_excludes_soft_deleted() {
        let storage: Arc<dyn EngineStorage> =
            Arc::new(SqliteStorageBuilder::new().in_memory().build().unwrap());
        let logbook = storage.logbook();

        for (id, worked, ts_secs) in [
            ("a", "K7ABC", 1_700_000_000_i64),
            ("b", "K7ABC", 1_700_001_000),
            ("c", "K7ABCD", 1_700_002_000),
            ("d", "k7abc", 1_700_003_000),
        ] {
            let mut qso = QsoRecordBuilder::new("W1AW", worked)
                .band(Band::Band20m)
                .mode(Mode::Ssb)
                .timestamp(Timestamp {
                    seconds: ts_secs,
                    nanos: 0,
                })
                .build();
            qso.local_id = id.to_string();
            logbook.insert_qso(&qso).await.unwrap();
        }
        logbook
            .soft_delete_qso("b", 1_700_900_000_000, false)
            .await
            .unwrap();

        let page = logbook.list_qso_history("k7abc", 10).await.unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.entries.len(), 2);
        assert_eq!(page.entries[0].local_id, "d");
        assert_eq!(page.entries[1].local_id, "a");

        let limited = logbook.list_qso_history("K7ABC", 1).await.unwrap();
        assert_eq!(limited.total, 2);
        assert_eq!(limited.entries.len(), 1);
        assert_eq!(limited.entries[0].local_id, "d");

        let zero = logbook.list_qso_history("K7ABC", 0).await.unwrap();
        assert_eq!(zero.total, 2);
        assert!(zero.entries.is_empty());

        let none = logbook.list_qso_history("NEVER", 5).await.unwrap();
        assert_eq!(none.total, 0);
        assert!(none.entries.is_empty());
    }

    #[tokio::test]
    async fn sqlite_storage_history_query_uses_expression_index() {
        let storage = Arc::new(SqliteStorageBuilder::new().in_memory().build().unwrap());
        // Seed enough rows that the planner prefers the expression index over
        // a full scan. Without enough rows, SQLite may pick SCAN even when an
        // index is available, since the cost difference is negligible for tiny
        // tables.
        for i in 0..32 {
            let mut qso = QsoRecordBuilder::new("W1AW", format!("K7AB{i}"))
                .band(Band::Band20m)
                .mode(Mode::Ssb)
                .timestamp(Timestamp {
                    seconds: 1_700_000_000 + i64::from(i),
                    nanos: 0,
                })
                .build();
            qso.local_id = format!("row-{i}");
            storage.logbook().insert_qso(&qso).await.unwrap();
        }

        let connection = storage.connection().unwrap();
        let mut statement = connection
            .prepare(
                "EXPLAIN QUERY PLAN \
                 SELECT record FROM qsos \
                 WHERE deleted_at_ms IS NULL \
                 AND UPPER(worked_callsign) = ? \
                 ORDER BY utc_timestamp_ms DESC, local_id DESC \
                 LIMIT ?",
            )
            .unwrap();
        statement
            .bind((1, Value::String("K7AB0".to_string())))
            .unwrap();
        statement.bind((2, Value::Integer(10))).unwrap();

        let mut plan = String::new();
        while let State::Row = statement.next().unwrap() {
            let detail = statement.read::<String, _>("detail").unwrap();
            plan.push_str(&detail);
            plan.push('\n');
        }

        assert!(
            plan.contains("idx_qsos_worked_callsign_upper"),
            "expected query plan to use idx_qsos_worked_callsign_upper, got:\n{plan}"
        );
    }
}
