//! Confirmed unsent uploads must not leave a remote deletion permanently queued.
#![allow(clippy::unwrap_used)]

use prost_types::Timestamp;
use qsoripper_core::proto::qsoripper::domain::QsoRecord;
use qsoripper_core::storage::{CreateOperation, LogbookStore, UploadCompletion};
use qsoripper_storage_memory::MemoryStorage;
use qsoripper_storage_sqlite::SqliteStorageBuilder;

async fn pending_create(
    store: &dyn LogbookStore,
    id: &str,
    alias: bool,
) -> (CreateOperation, QsoRecord) {
    let identity = store.logbook_identity().await.unwrap();
    let mut qso = QsoRecord {
        local_id: id.into(),
        ..Default::default()
    };
    if alias {
        qso.extra_fields
            .insert("APP_QRZLOG_LOGID".into(), "123".into());
    }
    let operation = CreateOperation {
        operation_id: format!("operation-{id}"),
        request_digest: vec![1],
        local_id: id.into(),
        qrz_sync_state: 2,
        lotw_sync_state: 1,
        qrz_logid: None,
    };
    store
        .create_qso_once(&identity, &operation, &qso)
        .await
        .unwrap();
    let mut tombstone = qso.clone();
    tombstone.deleted_at = Some(Timestamp {
        seconds: 1_700_000_000,
        nanos: 0,
    });
    let deleted = store
        .soft_delete_qso_if_unchanged(&qso, &tombstone, true)
        .await
        .unwrap()
        .unwrap();
    assert!(deleted.pending_remote_delete);
    (operation, deleted)
}

async fn exercise_unsent_cleanup(store: &dyn LogbookStore) {
    let (operation, deleted) = pending_create(store, "unsent", false).await;
    let claim = store
        .list_upload_claims()
        .await
        .unwrap()
        .into_iter()
        .find(|claim| claim.attempted_qso.local_id == "unsent")
        .unwrap();
    assert!(store
        .complete_upload_claim(&claim, UploadCompletion::NotSent, None)
        .await
        .unwrap());
    let saved = store.get_qso("unsent").await.unwrap().unwrap();
    assert_eq!(saved.deleted_at, deleted.deleted_at);
    assert!(!saved.pending_remote_delete);
    assert_eq!(
        store
            .get_create_operation(&operation.operation_id)
            .await
            .unwrap()
            .unwrap()
            .qrz_sync_state,
        4
    );
    assert!(store
        .list_upload_claims()
        .await
        .unwrap()
        .iter()
        .all(|item| item.attempted_qso.local_id != "unsent"));

    let (mut operation, deleted) = pending_create(store, "unknown", false).await;
    let claim = store
        .list_upload_claims()
        .await
        .unwrap()
        .into_iter()
        .find(|claim| claim.attempted_qso.local_id == "unknown")
        .unwrap();
    operation.qrz_sync_state = 5;
    store.complete_create_operation(&operation).await.unwrap();
    assert!(!store
        .complete_upload_claim(&claim, UploadCompletion::NotSent, None)
        .await
        .unwrap());
    assert_eq!(store.get_qso("unknown").await.unwrap().unwrap(), deleted);
    assert!(store
        .complete_upload_claim(&claim, UploadCompletion::NotSent, Some(2))
        .await
        .unwrap());
    assert!(
        !store
            .get_qso("unknown")
            .await
            .unwrap()
            .unwrap()
            .pending_remote_delete
    );

    let (_, deleted) = pending_create(store, "legacy", true).await;
    let claim = store
        .list_upload_claims()
        .await
        .unwrap()
        .into_iter()
        .find(|claim| claim.attempted_qso.local_id == "legacy")
        .unwrap();
    assert!(store
        .complete_upload_claim(&claim, UploadCompletion::NotSent, None)
        .await
        .unwrap());
    assert_eq!(store.get_qso("legacy").await.unwrap().unwrap(), deleted);
}

#[tokio::test]
async fn unsent_create_clears_remote_delete_only_when_safe() {
    let memory = MemoryStorage::new();
    exercise_unsent_cleanup(&memory).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unsent.sqlite");
    let sqlite = SqliteStorageBuilder::new().path(&path).build().unwrap();
    exercise_unsent_cleanup(&sqlite).await;
    drop(sqlite);
    let reopened = SqliteStorageBuilder::new().path(&path).build().unwrap();
    assert!(
        !reopened
            .get_qso("unsent")
            .await
            .unwrap()
            .unwrap()
            .pending_remote_delete
    );
    assert!(
        reopened
            .get_qso("legacy")
            .await
            .unwrap()
            .unwrap()
            .pending_remote_delete
    );
}
