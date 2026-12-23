//! Concurrent ADIF refresh coverage with isolated in-memory storage.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use prost_types::Timestamp;
use qsoripper_core::application::logbook::LogbookEngine;
use qsoripper_core::domain::qso::QsoRecordBuilder;
use qsoripper_core::proto::qsoripper::domain::{Band, Mode, QsoRecord};
use qsoripper_core::storage::{
    EngineStorage, LogbookCounts, LogbookStore, LookupSnapshotStore, QsoHistoryPage, QsoListQuery,
    StorageError, SyncMetadata,
};
use qsoripper_storage_memory::MemoryStorage;

#[derive(Default)]
struct RacingStore {
    inner: MemoryStorage,
    inject_list: AtomicBool,
    inject_cas: AtomicBool,
    reidentify: AtomicBool,
    delete: AtomicBool,
}

impl EngineStorage for RacingStore {
    fn logbook(&self) -> &dyn LogbookStore {
        self
    }
    fn lookup_snapshots(&self) -> &dyn LookupSnapshotStore {
        &self.inner
    }
    fn backend_name(&self) -> &'static str {
        "memory"
    }
}

#[tonic::async_trait]
impl LogbookStore for RacingStore {
    fn supports_atomic_qso_compare_and_swap(&self) -> bool {
        true
    }
    async fn insert_qso(&self, qso: &QsoRecord) -> Result<(), StorageError> {
        self.inner.insert_qso(qso).await
    }
    async fn update_qso(&self, qso: &QsoRecord) -> Result<bool, StorageError> {
        self.inner.update_qso(qso).await
    }
    async fn update_qso_if_unchanged(
        &self,
        expected: &QsoRecord,
        replacement: &QsoRecord,
    ) -> Result<bool, StorageError> {
        if self.inject_cas.swap(false, Ordering::SeqCst) {
            if let Some(mut current) = self.inner.get_qso(&expected.local_id).await? {
                current.worked_country = Some("concurrent country".into());
                self.inner.update_qso(&current).await?;
            }
        }
        self.inner
            .update_qso_if_unchanged(expected, replacement)
            .await
    }
    async fn update_qrz_sync_metadata(
        &self,
        id: &str,
        expected: Option<&Timestamp>,
        remote_id: &str,
    ) -> Result<Option<QsoRecord>, StorageError> {
        self.inner
            .update_qrz_sync_metadata(id, expected, remote_id)
            .await
    }
    async fn delete_qso(&self, id: &str) -> Result<bool, StorageError> {
        self.inner.delete_qso(id).await
    }
    async fn soft_delete_qso(
        &self,
        id: &str,
        time: i64,
        pending: bool,
    ) -> Result<bool, StorageError> {
        self.inner.soft_delete_qso(id, time, pending).await
    }
    async fn restore_qso(&self, id: &str) -> Result<bool, StorageError> {
        self.inner.restore_qso(id).await
    }
    async fn get_qso(&self, id: &str) -> Result<Option<QsoRecord>, StorageError> {
        self.inner.get_qso(id).await
    }
    async fn list_qsos(&self, query: &QsoListQuery) -> Result<Vec<QsoRecord>, StorageError> {
        let snapshot = self.inner.list_qsos(query).await?;
        if self.inject_list.swap(false, Ordering::SeqCst) {
            if let Some(existing) = snapshot.first() {
                let mut current = existing.clone();
                if self.reidentify.load(Ordering::SeqCst) {
                    if self.delete.load(Ordering::SeqCst) {
                        current.deleted_at = Some(Timestamp {
                            seconds: 1_700_000_001,
                            nanos: 0,
                        });
                    } else {
                        current.worked_callsign = "W2NEW".into();
                    }
                } else {
                    current.comment = Some("concurrent comment".into());
                }
                self.inner.update_qso(&current).await?;
            }
        }
        Ok(snapshot)
    }
    async fn list_qso_history(
        &self,
        call: &str,
        limit: u32,
    ) -> Result<QsoHistoryPage, StorageError> {
        self.inner.list_qso_history(call, limit).await
    }
    async fn qso_counts(&self) -> Result<LogbookCounts, StorageError> {
        self.inner.qso_counts().await
    }
    async fn get_sync_metadata(&self) -> Result<SyncMetadata, StorageError> {
        self.inner.get_sync_metadata().await
    }
    async fn upsert_sync_metadata(&self, metadata: &SyncMetadata) -> Result<(), StorageError> {
        self.inner.upsert_sync_metadata(metadata).await
    }
    async fn purge_deleted_qsos(
        &self,
        ids: &[String],
        older: Option<i64>,
    ) -> Result<u32, StorageError> {
        self.inner.purge_deleted_qsos(ids, older).await
    }
}

#[tokio::test]
async fn refresh_skips_deleted_or_reidentified_qso() -> Result<(), Box<dyn std::error::Error>> {
    for delete in [false, true] {
        let storage = Arc::new(RacingStore::default());
        let engine = LogbookEngine::new(storage.clone());
        let mut qso = QsoRecordBuilder::new("K7TST", "W1AW")
            .band(Band::Band20m)
            .mode(Mode::Cw)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        qso.notes = Some("old".into());
        let first = engine
            .import_adif_qsos(vec![qso.clone()], None, false)
            .await?;
        let id = first
            .affected_qsos
            .first()
            .ok_or("missing imported QSO")?
            .local_id
            .clone();
        storage.reidentify.store(true, Ordering::SeqCst);
        storage.delete.store(delete, Ordering::SeqCst);
        storage.inject_list.store(true, Ordering::SeqCst);
        qso.notes = Some("new".into());
        let result = engine.import_adif_qsos(vec![qso], None, true).await?;
        let stored = storage.inner.get_qso(&id).await?.ok_or("missing QSO")?;
        assert_eq!(result.records_updated, 0);
        assert_eq!(result.records_skipped, 1);
        assert_eq!(stored.notes.as_deref(), Some("old"));
        if delete {
            assert!(stored.deleted_at.is_some());
        } else {
            assert_eq!(stored.worked_callsign, "W2NEW");
        }
    }
    Ok(())
}

#[tokio::test]
async fn refresh_retains_edits_before_and_during_conditional_write(
) -> Result<(), Box<dyn std::error::Error>> {
    let storage = Arc::new(RacingStore::default());
    let engine = LogbookEngine::new(storage.clone());
    let mut qso = QsoRecordBuilder::new("K7TST", "W1AW")
        .band(Band::Band20m)
        .mode(Mode::Cw)
        .timestamp(Timestamp {
            seconds: 1_700_000_000,
            nanos: 0,
        })
        .build();
    qso.notes = Some("old".into());
    let first = engine
        .import_adif_qsos(vec![qso.clone()], None, false)
        .await?;
    let id = first
        .affected_qsos
        .first()
        .ok_or("missing imported QSO")?
        .local_id
        .clone();
    storage.inject_list.store(true, Ordering::SeqCst);
    storage.inject_cas.store(true, Ordering::SeqCst);
    qso.notes = Some("new".into());
    let result = engine.import_adif_qsos(vec![qso], None, true).await?;
    let stored = storage
        .inner
        .get_qso(&id)
        .await?
        .ok_or("missing stored QSO")?;
    assert_eq!(result.records_updated, 1);
    assert_eq!(stored.notes.as_deref(), Some("new"));
    assert_eq!(stored.comment.as_deref(), Some("concurrent comment"));
    assert_eq!(stored.worked_country.as_deref(), Some("concurrent country"));
    assert!(!storage.inject_cas.load(Ordering::SeqCst));
    Ok(())
}
