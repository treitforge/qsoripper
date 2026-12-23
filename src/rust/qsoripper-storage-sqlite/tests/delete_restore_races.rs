//! Interleaved QSO edits and delete/restore operations.
#![allow(clippy::unwrap_used)]

use prost_types::Timestamp;
use qsoripper_core::application::logbook::LogbookEngine;
use qsoripper_core::proto::qsoripper::domain::QsoRecord;
use qsoripper_core::storage::{
    EngineStorage, LogbookCounts, LogbookStore, LookupSnapshotStore, QsoHistoryPage, QsoListQuery,
    StorageError, SyncMetadata,
};
use qsoripper_storage_memory::MemoryStorage;
use qsoripper_storage_sqlite::SqliteStorageBuilder;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

struct InterleavedStore {
    base: Arc<dyn EngineStorage>,
    other: Arc<dyn EngineStorage>,
    injected: AtomicBool,
    comment: &'static str,
}

impl EngineStorage for InterleavedStore {
    fn logbook(&self) -> &dyn LogbookStore {
        self
    }
    fn lookup_snapshots(&self) -> &dyn LookupSnapshotStore {
        self.base.lookup_snapshots()
    }
    fn backend_name(&self) -> &'static str {
        "interleaved-test"
    }
}

#[tonic::async_trait]
impl LogbookStore for InterleavedStore {
    async fn try_upload_lease(
        &self,
        local_id: &str,
        provider: qsoripper_core::storage::CreateSyncProvider,
    ) -> Result<Option<Box<dyn Send>>, StorageError> {
        self.base
            .logbook()
            .try_upload_lease(local_id, provider)
            .await
    }

    async fn has_unresolved_qrz_delete(&self, local_id: &str) -> Result<bool, StorageError> {
        self.base
            .logbook()
            .has_unresolved_qrz_delete(local_id)
            .await
    }

    fn supports_atomic_qso_compare_and_swap(&self) -> bool {
        true
    }

    async fn update_qso_if_unchanged(
        &self,
        expected: &QsoRecord,
        replacement: &QsoRecord,
    ) -> Result<bool, StorageError> {
        if !self.injected.swap(true, Ordering::SeqCst) {
            let mut concurrent = expected.clone();
            concurrent.comment = Some(self.comment.into());
            assert!(
                self.other
                    .logbook()
                    .update_qso_if_unchanged(expected, &concurrent)
                    .await?
            );
        }
        self.base
            .logbook()
            .update_qso_if_unchanged(expected, replacement)
            .await
    }
    async fn insert_qso(&self, q: &QsoRecord) -> Result<(), StorageError> {
        self.base.logbook().insert_qso(q).await
    }
    async fn update_qso(&self, q: &QsoRecord) -> Result<bool, StorageError> {
        self.base.logbook().update_qso(q).await
    }
    async fn update_qrz_sync_metadata(
        &self,
        id: &str,
        at: Option<&Timestamp>,
        remote: &str,
    ) -> Result<Option<QsoRecord>, StorageError> {
        self.base
            .logbook()
            .update_qrz_sync_metadata(id, at, remote)
            .await
    }
    async fn delete_qso(&self, id: &str) -> Result<bool, StorageError> {
        self.base.logbook().delete_qso(id).await
    }
    async fn soft_delete_qso(&self, id: &str, at: i64, remote: bool) -> Result<bool, StorageError> {
        self.base.logbook().soft_delete_qso(id, at, remote).await
    }
    async fn soft_delete_qso_if_unchanged(
        &self,
        expected: &QsoRecord,
        replacement: &QsoRecord,
        remote: bool,
    ) -> Result<Option<QsoRecord>, StorageError> {
        if !self.injected.swap(true, Ordering::SeqCst) {
            let mut concurrent = expected.clone();
            if self.comment == "link id" {
                concurrent.qrz_logid = Some("42".into());
            } else {
                concurrent.comment = Some(self.comment.into());
            }
            assert!(
                self.other
                    .logbook()
                    .update_qso_if_unchanged(expected, &concurrent)
                    .await?
            );
        }
        self.base
            .logbook()
            .soft_delete_qso_if_unchanged(expected, replacement, remote)
            .await
    }
    async fn restore_qso(&self, id: &str) -> Result<bool, StorageError> {
        self.base.logbook().restore_qso(id).await
    }
    async fn get_qso(&self, id: &str) -> Result<Option<QsoRecord>, StorageError> {
        self.base.logbook().get_qso(id).await
    }
    async fn list_qsos(&self, query: &QsoListQuery) -> Result<Vec<QsoRecord>, StorageError> {
        self.base.logbook().list_qsos(query).await
    }
    async fn list_qso_history(
        &self,
        call: &str,
        limit: u32,
    ) -> Result<QsoHistoryPage, StorageError> {
        self.base.logbook().list_qso_history(call, limit).await
    }
    async fn qso_counts(&self) -> Result<LogbookCounts, StorageError> {
        self.base.logbook().qso_counts().await
    }
    async fn get_sync_metadata(&self) -> Result<SyncMetadata, StorageError> {
        self.base.logbook().get_sync_metadata().await
    }
    async fn upsert_sync_metadata(&self, metadata: &SyncMetadata) -> Result<(), StorageError> {
        self.base.logbook().upsert_sync_metadata(metadata).await
    }
    async fn purge_deleted_qsos(
        &self,
        ids: &[String],
        older: Option<i64>,
    ) -> Result<u32, StorageError> {
        self.base.logbook().purge_deleted_qsos(ids, older).await
    }
}

async fn exercise_interleaved_operations(
    base: Arc<dyn EngineStorage>,
    other: Arc<dyn EngineStorage>,
) {
    let qso = QsoRecord {
        local_id: "race-qso".into(),
        qrz_logid: Some("42".into()),
        ..Default::default()
    };
    base.logbook().insert_qso(&qso).await.unwrap();
    let deleting = LogbookEngine::new(Arc::new(InterleavedStore {
        base: base.clone(),
        other: other.clone(),
        injected: AtomicBool::new(false),
        comment: "during delete",
    }));
    let deleted = deleting.delete_qso(&qso.local_id, true).await.unwrap();
    assert_eq!(deleted.comment.as_deref(), Some("during delete"));
    assert!(deleted.deleted_at.is_some());
    assert!(deleted.pending_remote_delete);

    let re_deleted = LogbookEngine::new(base.clone())
        .delete_qso(&qso.local_id, false)
        .await
        .unwrap();
    assert!(re_deleted.pending_remote_delete);
    assert_eq!(re_deleted.deleted_at, deleted.deleted_at);

    let restoring = LogbookEngine::new(Arc::new(InterleavedStore {
        base,
        other,
        injected: AtomicBool::new(false),
        comment: "during restore",
    }));
    let restored = restoring.restore_qso(&qso.local_id).await.unwrap();
    assert_eq!(restored.comment.as_deref(), Some("during restore"));
    assert!(restored.deleted_at.is_none());
    assert!(!restored.pending_remote_delete);
}

#[tokio::test]
async fn delete_and_restore_preserve_interleaved_protected_edits() {
    let memory: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
    exercise_interleaved_operations(memory.clone(), memory).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("race.sqlite");
    let first: Arc<dyn EngineStorage> =
        Arc::new(SqliteStorageBuilder::new().path(&path).build().unwrap());
    let second: Arc<dyn EngineStorage> =
        Arc::new(SqliteStorageBuilder::new().path(&path).build().unwrap());
    exercise_interleaved_operations(first, second).await;
}

async fn exercise_delete_intent_after_link(
    base: Arc<dyn EngineStorage>,
    other: Arc<dyn EngineStorage>,
) {
    let qso = QsoRecord {
        local_id: "link-race".into(),
        ..Default::default()
    };
    base.logbook().insert_qso(&qso).await.unwrap();
    let deleting = LogbookEngine::new(Arc::new(InterleavedStore {
        base,
        other,
        injected: AtomicBool::new(false),
        comment: "link id",
    }));
    let deleted = deleting.delete_qso(&qso.local_id, true).await.unwrap();
    assert_eq!(deleted.qrz_logid.as_deref(), Some("42"));
    assert!(deleted.pending_remote_delete);
}

async fn exercise_delete_intent_during_upload(store: &dyn LogbookStore) {
    use qsoripper_core::storage::{CreateOperation, CreateSyncProvider};
    let identity = store.logbook_identity().await.unwrap();
    let qso = QsoRecord {
        local_id: "upload-race".into(),
        ..Default::default()
    };
    let operation = CreateOperation {
        operation_id: "op-upload".into(),
        request_digest: vec![1],
        local_id: qso.local_id.clone(),
        qrz_sync_state: 2,
        lotw_sync_state: 1,
        qrz_logid: None,
    };
    store
        .create_qso_once(&identity, &operation, &qso)
        .await
        .unwrap();
    assert!(store
        .has_unresolved_create_sync(&qso.local_id, CreateSyncProvider::Qrz)
        .await
        .unwrap());
    let mut deleted = qso.clone();
    deleted.deleted_at = Some(Timestamp {
        seconds: 1_700_000_000,
        nanos: 0,
    });
    let result = store
        .soft_delete_qso_if_unchanged(&qso, &deleted, true)
        .await
        .unwrap()
        .unwrap();
    assert!(result.pending_remote_delete);
    assert!(result.qrz_logid.is_none());
}

#[tokio::test]
async fn remote_delete_intent_tracks_concurrent_qrz_link_and_pending_upload() {
    let memory: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
    exercise_delete_intent_after_link(memory.clone(), memory.clone()).await;
    exercise_delete_intent_during_upload(memory.logbook()).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("delete-intent.sqlite");
    let first: Arc<dyn EngineStorage> =
        Arc::new(SqliteStorageBuilder::new().path(&path).build().unwrap());
    let second: Arc<dyn EngineStorage> =
        Arc::new(SqliteStorageBuilder::new().path(&path).build().unwrap());
    exercise_delete_intent_after_link(first.clone(), second).await;
    exercise_delete_intent_during_upload(first.logbook()).await;
}
