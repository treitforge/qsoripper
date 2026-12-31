//! Domain-facing storage contracts implemented by persistence adapters.

use crate::proto::qsoripper::domain::QsoRecord;
use crate::storage::{
    CreateOnceResult, CreateOperation, CreateSyncProvider, LogbookCounts, LookupSnapshot,
    QsoHistoryPage, QsoListQuery, StorageError, SyncMetadata, UploadClaim, UploadCompletion,
};
use prost_types::Timestamp;

/// Root engine-owned storage abstraction used by application services.
pub trait EngineStorage: Send + Sync {
    /// Return the logbook-oriented storage surface.
    fn logbook(&self) -> &dyn LogbookStore;

    /// Return the persisted lookup snapshot surface.
    fn lookup_snapshots(&self) -> &dyn LookupSnapshotStore;

    /// Return a stable backend name for diagnostics and bootstrap logs.
    fn backend_name(&self) -> &'static str;
}

/// Persistence operations for the QSO logbook and sync metadata.
#[tonic::async_trait]
pub trait LogbookStore: Send + Sync {
    /// The activation store shares the QSO database and its lifetime.
    fn activations(&self) -> Option<&dyn super::ActivationStore> {
        None
    }

    /// Acquire an exclusive provider/QSO upload lease without waiting.
    /// The lease is released when its value is dropped.
    async fn try_upload_lease(
        &self,
        _local_id: &str,
        _provider: CreateSyncProvider,
    ) -> Result<Option<Box<dyn Send>>, StorageError> {
        Err(StorageError::Unsupported(
            "remote upload coordination".into(),
        ))
    }

    /// Check whether a prior QRZ delete has an unconfirmed outcome.
    async fn has_unresolved_qrz_delete(&self, _local_id: &str) -> Result<bool, StorageError> {
        Err(StorageError::Unsupported(
            "remote delete coordination".into(),
        ))
    }

    /// Record a QRZ delete attempt if the current QSO still requests it.
    /// The caller must hold the QSO's QRZ lease until completion.
    async fn begin_qrz_delete(&self, _local_id: &str) -> Result<Option<String>, StorageError> {
        Err(StorageError::Unsupported(
            "remote delete coordination".into(),
        ))
    }

    /// Clear a confirmed QRZ delete and its journal atomically.
    /// The caller must hold the same QRZ lease used to begin the attempt.
    async fn complete_qrz_delete(
        &self,
        _local_id: &str,
        _logid: &str,
    ) -> Result<bool, StorageError> {
        Err(StorageError::Unsupported(
            "remote delete coordination".into(),
        ))
    }

    /// List unresolved provider uploads, including claims left by prior processes.
    async fn list_upload_claims(&self) -> Result<Vec<UploadClaim>, StorageError> {
        Err(StorageError::Unsupported(
            "remote upload coordination".into(),
        ))
    }

    /// Create a durable claim, or return the matching create operation claim.
    /// The caller must hold the matching upload lease.
    async fn begin_upload_claim(
        &self,
        _local_id: &str,
        _provider: CreateSyncProvider,
        _create_operation_id: Option<&str>,
    ) -> Result<Option<UploadClaim>, StorageError> {
        Err(StorageError::Unsupported(
            "remote upload coordination".into(),
        ))
    }

    /// Atomically apply an outcome and update the claim and create journal.
    /// A stale revision must not alter a newer attempt.
    async fn complete_upload_claim(
        &self,
        _claim: &UploadClaim,
        _completion: UploadCompletion,
        _audit_action: Option<i32>,
    ) -> Result<bool, StorageError> {
        Err(StorageError::Unsupported(
            "remote upload coordination".into(),
        ))
    }

    /// Get the stable identity of this logbook instance.
    async fn logbook_identity(&self) -> Result<String, StorageError> {
        Err(StorageError::Unsupported("idempotent creation".into()))
    }

    /// Find a committed operation. The caller must compare its digest.
    async fn get_create_operation(
        &self,
        _operation_id: &str,
    ) -> Result<Option<CreateOperation>, StorageError> {
        Err(StorageError::Unsupported("idempotent creation".into()))
    }

    /// Check for a pending or unknown create sync for a QSO and provider.
    async fn has_unresolved_create_sync(
        &self,
        _local_id: &str,
        _provider: CreateSyncProvider,
    ) -> Result<bool, StorageError> {
        Err(StorageError::Unsupported("idempotent creation".into()))
    }

    /// Atomically verify identity, insert the QSO and journal, or return the prior operation.
    async fn create_qso_once(
        &self,
        _expected_logbook_id: &str,
        _operation: &CreateOperation,
        _qso: &QsoRecord,
    ) -> Result<CreateOnceResult, StorageError> {
        Err(StorageError::Unsupported("idempotent creation".into()))
    }

    /// Seal a rejected operation or return the operation that won the race.
    /// A rejected operation has an empty local ID and no synchronization data.
    async fn reject_qso_once(
        &self,
        _expected_logbook_id: &str,
        _operation: &CreateOperation,
    ) -> Result<CreateOnceResult, StorageError> {
        Err(StorageError::Unsupported("idempotent creation".into()))
    }

    /// Record known results of the first attempt at remote synchronization.
    async fn complete_create_operation(
        &self,
        _operation: &CreateOperation,
    ) -> Result<(), StorageError> {
        Err(StorageError::Unsupported("idempotent creation".into()))
    }
    /// Whether conditional updates are atomic for this store.
    fn supports_atomic_qso_compare_and_swap(&self) -> bool {
        false
    }

    /// Insert a new QSO.
    async fn insert_qso(&self, qso: &QsoRecord) -> Result<(), StorageError>;

    /// Update an existing QSO. Returns `true` when a row was updated.
    async fn update_qso(&self, qso: &QsoRecord) -> Result<bool, StorageError>;

    /// Replace a QSO only when its persisted record is semantically equal to
    /// `expected`. Implementations must not compare protobuf wire bytes because
    /// map serialization order is not stable. Production stores must make the
    /// semantic comparison and update atomic so a stale snapshot cannot
    /// overwrite a concurrent operator edit.
    async fn update_qso_if_unchanged(
        &self,
        expected: &QsoRecord,
        replacement: &QsoRecord,
    ) -> Result<bool, StorageError> {
        let Some(current) = self.get_qso(&expected.local_id).await? else {
            return Ok(false);
        };
        if !crate::domain::qso::qso_semantically_equal(&current, expected) {
            return Ok(false);
        }
        self.update_qso(replacement).await
    }

    /// Apply a QRZ download only if the record is unchanged and no QRZ upload
    /// claim exists. The claim check and update must be atomic.
    async fn update_qso_if_unchanged_and_no_qrz_claim(
        &self,
        _expected: &QsoRecord,
        _replacement: &QsoRecord,
    ) -> Result<bool, StorageError> {
        Err(StorageError::Unsupported("guarded QRZ download".into()))
    }

    /// Atomically replace the keeper and remove the other snapshots during
    /// startup repair. Return false if any snapshot changed or any member has
    /// an unresolved upload or delete. A single snapshot permits backfill.
    async fn repair_qrz_group_if_unchanged(
        &self,
        _expected: &[QsoRecord],
        _keeper: &QsoRecord,
    ) -> Result<bool, StorageError> {
        Err(StorageError::Unsupported("atomic QRZ repair".into()))
    }

    /// Patch QRZ sync metadata onto the current row without overwriting other QSO fields.
    ///
    /// Implementations must update atomically against their storage lock/transaction so
    /// concurrent operator edits cannot be replaced by stale upload snapshots. If the
    /// current row still has `expected_updated_at`, the row becomes `SYNCED`; otherwise
    /// only QRZ metadata is patched and the row remains pending as `MODIFIED`, except
    /// existing conflict rows remain `CONFLICT`. If the row was soft-deleted before
    /// the patch, implementations must preserve the tombstone, record the QRZ logid,
    /// and set `pending_remote_delete` so a later sync removes the remote row.
    async fn update_qrz_sync_metadata(
        &self,
        local_id: &str,
        expected_updated_at: Option<&Timestamp>,
        qrz_logid: &str,
    ) -> Result<Option<QsoRecord>, StorageError>;

    /// Delete a QSO by local ID. Returns `true` when a row was removed.
    async fn delete_qso(&self, local_id: &str) -> Result<bool, StorageError>;

    /// Soft-delete a QSO by local ID, setting `deleted_at` and optionally
    /// queuing it for remote QRZ delete on the next sync. Returns `true` when
    /// a row was found and updated.
    ///
    /// `deleted_at_ms` is the wall-clock millisecond stamp recorded as the
    /// tombstone time. `pending_remote_delete` should be `true` when the row
    /// has a `qrz_logid` and the caller asked for remote deletion.
    async fn soft_delete_qso(
        &self,
        local_id: &str,
        deleted_at_ms: i64,
        pending_remote_delete: bool,
    ) -> Result<bool, StorageError>;

    /// Atomically apply a conditional tombstone and preserve the requested
    /// remote-delete intent if a QRZ upload is in flight without a remote ID.
    /// Return the stored record, or None when the snapshot changed.
    async fn soft_delete_qso_if_unchanged(
        &self,
        _expected: &QsoRecord,
        _replacement: &QsoRecord,
        _delete_from_qrz: bool,
    ) -> Result<Option<QsoRecord>, StorageError> {
        Err(StorageError::Unsupported("atomic QSO deletion".into()))
    }

    /// Restore a previously soft-deleted QSO. Clears `deleted_at` and
    /// `pending_remote_delete`. Returns `true` when a row was found and
    /// restored.
    async fn restore_qso(&self, local_id: &str) -> Result<bool, StorageError>;

    /// Load a single QSO by local ID.
    async fn get_qso(&self, local_id: &str) -> Result<Option<QsoRecord>, StorageError>;

    /// List QSOs using the provided query object.
    async fn list_qsos(&self, query: &QsoListQuery) -> Result<Vec<QsoRecord>, StorageError>;

    /// Include deleted rows. Two matches suffice to detect an ambiguous legacy key.
    async fn find_import_key(
        &self,
        key: &crate::domain::import::ImportKey,
    ) -> Result<Vec<QsoRecord>, StorageError> {
        let rows = self
            .list_qsos(&QsoListQuery {
                deleted_filter: crate::storage::DeletedRecordsFilter::All,
                ..QsoListQuery::default()
            })
            .await?;
        Ok(rows
            .into_iter()
            .filter(|row| crate::domain::import::ImportKey::keys(row).any(|k| k == *key))
            .take(2)
            .collect())
    }

    /// Return prior QSOs with a worked callsign (exact match, case-insensitive),
    /// excluding soft-deleted rows. Results are ordered most-recent-first and
    /// capped at `limit` entries; the returned `total` reflects the unbounded
    /// active-row count so callers can render "showing N of TOTAL" without a
    /// second query. A `limit` of zero returns no entries but still populates
    /// `total`.
    async fn list_qso_history(
        &self,
        worked_callsign: &str,
        limit: u32,
    ) -> Result<QsoHistoryPage, StorageError>;

    /// Return aggregate counts derived from locally persisted QSOs.
    async fn qso_counts(&self) -> Result<LogbookCounts, StorageError>;

    /// Return the persisted remote sync metadata snapshot.
    async fn get_sync_metadata(&self) -> Result<SyncMetadata, StorageError>;

    /// Replace the persisted remote sync metadata snapshot.
    async fn upsert_sync_metadata(&self, metadata: &SyncMetadata) -> Result<(), StorageError>;

    /// Save one provider's fields atomically without replacing another provider's progress.
    async fn update_provider_metadata(
        &self,
        _provider: CreateSyncProvider,
        _metadata: &SyncMetadata,
    ) -> Result<(), StorageError> {
        Err(StorageError::Unsupported("provider sync metadata".into()))
    }

    /// Permanently remove soft-deleted QSOs matching the provided filters.
    ///
    /// Only rows with `deleted_at IS NOT NULL` are eligible. When `local_ids`
    /// is non-empty, only those IDs are considered. When `older_than_ms` is
    /// `Some(cutoff)`, only rows with `deleted_at <= cutoff` are eligible.
    /// Returns the number of rows removed.
    async fn purge_deleted_qsos(
        &self,
        local_ids: &[String],
        older_than_ms: Option<i64>,
    ) -> Result<u32, StorageError>;

    /// Purge one deleted QSO only if the complete record is unchanged.
    async fn purge_deleted_qso_if_unchanged(
        &self,
        _expected: &QsoRecord,
    ) -> Result<bool, StorageError> {
        Err(StorageError::Unsupported("conditional QSO purge".into()))
    }
}

/// Persistence operations for callsign lookup snapshots stored below the hot cache.
#[tonic::async_trait]
pub trait LookupSnapshotStore: Send + Sync {
    /// Load a persisted lookup snapshot by callsign.
    async fn get_lookup_snapshot(
        &self,
        callsign: &str,
    ) -> Result<Option<LookupSnapshot>, StorageError>;

    /// Insert or replace a persisted lookup snapshot.
    async fn upsert_lookup_snapshot(&self, snapshot: &LookupSnapshot) -> Result<(), StorageError>;

    /// Delete a persisted lookup snapshot by callsign. Returns `true` when removed.
    async fn delete_lookup_snapshot(&self, callsign: &str) -> Result<bool, StorageError>;
}
