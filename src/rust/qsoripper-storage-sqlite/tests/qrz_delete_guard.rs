//! QRZ delete journal and restore safety tests.
#![allow(clippy::unwrap_used)]

use qsoripper_core::application::logbook::{LogbookEngine, LogbookError};
use qsoripper_core::proto::qsoripper::domain::{QsoRecord, SyncStatus};
use qsoripper_core::storage::{CreateSyncProvider, EngineStorage};
use qsoripper_storage_memory::MemoryStorage;
use qsoripper_storage_sqlite::SqliteStorageBuilder;
use std::sync::Arc;

async fn exercise_delete_journal(storage: Arc<dyn EngineStorage>) {
    let store = storage.logbook();
    let qso = QsoRecord {
        local_id: "delete-guard".into(),
        qrz_logid: Some("12345".into()),
        sync_status: SyncStatus::Synced.into(),
        comment: Some("keep this edit".into()),
        extra_fields: [
            ("APP_QRZLOG_LOGID".into(), "12345".into()),
            ("APP_QRZ_LOGID".into(), "12345".into()),
        ]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    store.insert_qso(&qso).await.unwrap();
    store
        .soft_delete_qso(&qso.local_id, 1_700_000_000_000, true)
        .await
        .unwrap();
    let engine = LogbookEngine::new(storage.clone());
    let lease = store
        .try_upload_lease(&qso.local_id, CreateSyncProvider::Qrz)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store
            .begin_qrz_delete(&qso.local_id)
            .await
            .unwrap()
            .as_deref(),
        Some("12345")
    );
    assert!(store
        .has_unresolved_qrz_delete(&qso.local_id)
        .await
        .unwrap());
    assert!(matches!(
        engine.restore_qso(&qso.local_id).await,
        Err(LogbookError::RemoteDeleteInProgress)
    ));
    assert!(store.update_qso(&qso).await.is_err());
    assert!(store.restore_qso(&qso.local_id).await.is_err());
    assert!(store.delete_qso(&qso.local_id).await.is_err());
    assert!(store
        .purge_deleted_qsos(&[qso.local_id.clone()], None)
        .await
        .is_err());

    drop(lease);
    assert!(matches!(
        engine.restore_qso(&qso.local_id).await,
        Err(LogbookError::RemoteDeleteUnknown)
    ));
    let lease = store
        .try_upload_lease(&qso.local_id, CreateSyncProvider::Qrz)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store
            .begin_qrz_delete(&qso.local_id)
            .await
            .unwrap()
            .as_deref(),
        Some("12345")
    );
    assert!(!store
        .complete_qrz_delete(&qso.local_id, "wrong-id")
        .await
        .unwrap());
    assert!(store
        .complete_qrz_delete(&qso.local_id, "12345")
        .await
        .unwrap());
    drop(lease);
    let restored = engine.restore_qso(&qso.local_id).await.unwrap();
    assert!(restored.deleted_at.is_none());
    assert!(restored.qrz_logid.is_none());
    assert!(!restored.pending_remote_delete);
    assert_eq!(restored.sync_status, SyncStatus::LocalOnly as i32);
    assert_eq!(restored.comment.as_deref(), Some("keep this edit"));
    assert!(!restored.extra_fields.contains_key("APP_QRZLOG_LOGID"));
    assert!(!restored.extra_fields.contains_key("APP_QRZ_LOGID"));
}

#[tokio::test]
async fn delete_journal_blocks_stale_writes_and_restore_until_confirmed() {
    exercise_delete_journal(Arc::new(MemoryStorage::new())).await;
    exercise_delete_journal(Arc::new(
        SqliteStorageBuilder::new().in_memory().build().unwrap(),
    ))
    .await;
}

#[tokio::test]
async fn delete_uncertainty_survives_sqlite_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("delete.sqlite");
    let store = SqliteStorageBuilder::new().path(&path).build().unwrap();
    let qso = QsoRecord {
        local_id: "restart".into(),
        qrz_logid: Some("12345".into()),
        ..Default::default()
    };
    store.logbook().insert_qso(&qso).await.unwrap();
    store
        .logbook()
        .soft_delete_qso("restart", 1_700_000_000_000, true)
        .await
        .unwrap();
    let lease = store
        .logbook()
        .try_upload_lease("restart", CreateSyncProvider::Qrz)
        .await
        .unwrap()
        .unwrap();
    store.logbook().begin_qrz_delete("restart").await.unwrap();
    drop(lease);
    drop(store);
    let reopened: Arc<dyn EngineStorage> =
        Arc::new(SqliteStorageBuilder::new().path(&path).build().unwrap());
    assert!(reopened
        .logbook()
        .has_unresolved_qrz_delete("restart")
        .await
        .unwrap());
    assert!(matches!(
        LogbookEngine::new(reopened).restore_qso("restart").await,
        Err(LogbookError::RemoteDeleteUnknown)
    ));
}

#[tokio::test]
async fn completed_delete_removes_legacy_ids_across_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("completed-delete.sqlite");
    let storage = SqliteStorageBuilder::new().path(&path).build().unwrap();
    let qso = QsoRecord {
        local_id: "legacy-delete".into(),
        qrz_logid: Some("12345".into()),
        extra_fields: [
            ("APP_QRZLOG_LOGID".into(), "12345".into()),
            ("APP_QRZ_LOGID".into(), "12345".into()),
        ]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let store = storage.logbook();
    store.insert_qso(&qso).await.unwrap();
    store
        .soft_delete_qso(&qso.local_id, 1_700_000_000_000, true)
        .await
        .unwrap();
    let lease = store
        .try_upload_lease(&qso.local_id, CreateSyncProvider::Qrz)
        .await
        .unwrap()
        .unwrap();
    store
        .begin_qrz_delete(&qso.local_id)
        .await
        .unwrap()
        .unwrap();
    assert!(store
        .complete_qrz_delete(&qso.local_id, "12345")
        .await
        .unwrap());
    drop(lease);
    drop(storage);
    let reopened: Arc<dyn EngineStorage> =
        Arc::new(SqliteStorageBuilder::new().path(&path).build().unwrap());
    let restored = LogbookEngine::new(reopened)
        .restore_qso(&qso.local_id)
        .await
        .unwrap();
    assert!(restored.qrz_logid.is_none());
    assert!(!restored.extra_fields.contains_key("APP_QRZLOG_LOGID"));
    assert!(!restored.extra_fields.contains_key("APP_QRZ_LOGID"));
}

#[tokio::test]
async fn delete_preflight_rejects_ambiguous_and_invalid_ids() {
    for storage in [
        Arc::new(MemoryStorage::new()) as Arc<dyn EngineStorage>,
        Arc::new(SqliteStorageBuilder::new().in_memory().build().unwrap()),
    ] {
        let store = storage.logbook();
        let owner = QsoRecord {
            local_id: "owner".into(),
            qrz_logid: Some("12345".into()),
            ..Default::default()
        };
        let duplicate = QsoRecord {
            local_id: "duplicate".into(),
            qrz_logid: Some("12345".into()),
            ..Default::default()
        };
        let invalid = QsoRecord {
            local_id: "invalid".into(),
            qrz_logid: Some("1,2".into()),
            ..Default::default()
        };
        for qso in [&owner, &duplicate, &invalid] {
            store.insert_qso(qso).await.unwrap();
        }
        for id in ["duplicate", "invalid"] {
            store
                .soft_delete_qso(id, 1_700_000_000_000, true)
                .await
                .unwrap();
            assert!(store.begin_qrz_delete(id).await.is_err());
            assert!(!store.has_unresolved_qrz_delete(id).await.unwrap());
        }
    }
}
