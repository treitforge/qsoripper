//! Startup repair must not discard records when another client changes them.
#![allow(clippy::unwrap_used)]

use qsoripper_core::proto::qsoripper::domain::QsoRecord;
use qsoripper_core::storage::{CreateOperation, LogbookStore};
use qsoripper_storage_memory::MemoryStorage;
use qsoripper_storage_sqlite::SqliteStorageBuilder;

async fn exercise_group_repair(store: &dyn LogbookStore) {
    let keeper = QsoRecord {
        local_id: "keeper".into(),
        qrz_logid: Some("42".into()),
        ..Default::default()
    };
    let victim = QsoRecord {
        local_id: "victim".into(),
        qrz_logid: Some("42".into()),
        notes: Some("keep me".into()),
        ..Default::default()
    };
    store.insert_qso(&keeper).await.unwrap();
    store.insert_qso(&victim).await.unwrap();
    let mut merged = keeper.clone();
    merged.notes.clone_from(&victim.notes);

    let mut changed = victim.clone();
    changed.comment = Some("new edit".into());
    assert!(store
        .update_qso_if_unchanged(&victim, &changed)
        .await
        .unwrap());
    assert!(!store
        .repair_qrz_group_if_unchanged(&[keeper.clone(), victim], &merged)
        .await
        .unwrap());
    assert_eq!(store.get_qso("keeper").await.unwrap().unwrap(), keeper);
    assert_eq!(store.get_qso("victim").await.unwrap().unwrap(), changed);

    assert!(store
        .repair_qrz_group_if_unchanged(&[keeper.clone(), changed], &merged)
        .await
        .unwrap());
    assert_eq!(store.get_qso("keeper").await.unwrap().unwrap(), merged);
    assert!(store.get_qso("victim").await.unwrap().is_none());
}

async fn exercise_pending_claim_guard(store: &dyn LogbookStore) {
    let identity = store.logbook_identity().await.unwrap();
    let pending = QsoRecord {
        local_id: "pending".into(),
        qrz_logid: Some("90".into()),
        ..Default::default()
    };
    let operation = CreateOperation {
        operation_id: "op".into(),
        request_digest: vec![1],
        local_id: pending.local_id.clone(),
        qrz_sync_state: 2,
        lotw_sync_state: 1,
        qrz_logid: None,
    };
    store
        .create_qso_once(&identity, &operation, &pending)
        .await
        .unwrap();
    let other = QsoRecord {
        local_id: "other".into(),
        qrz_logid: Some("90".into()),
        ..Default::default()
    };
    store.insert_qso(&other).await.unwrap();
    let mut merged = other.clone();
    merged.notes = Some("merged".into());
    assert!(!store
        .repair_qrz_group_if_unchanged(&[other.clone(), pending.clone()], &merged)
        .await
        .unwrap());
    assert_eq!(store.get_qso("other").await.unwrap().unwrap(), other);
    assert_eq!(store.get_qso("pending").await.unwrap().unwrap(), pending);
    assert!(!store
        .repair_qrz_group_if_unchanged(&[pending.clone()], &pending)
        .await
        .unwrap());
}

async fn exercise_pending_delete_guard(store: &dyn LogbookStore) {
    use qsoripper_core::storage::CreateSyncProvider;
    let pending = QsoRecord {
        local_id: "pending-delete".into(),
        qrz_logid: Some("100".into()),
        deleted_at: Some(prost_types::Timestamp {
            seconds: 1_700_000_000,
            nanos: 0,
        }),
        pending_remote_delete: true,
        ..Default::default()
    };
    store.insert_qso(&pending).await.unwrap();
    let lease = store
        .try_upload_lease(&pending.local_id, CreateSyncProvider::Qrz)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store
            .begin_qrz_delete(&pending.local_id)
            .await
            .unwrap()
            .as_deref(),
        Some("100")
    );
    drop(lease);
    let other = QsoRecord {
        local_id: "delete-other".into(),
        qrz_logid: Some("100".into()),
        ..Default::default()
    };
    store.insert_qso(&other).await.unwrap();
    assert!(!store
        .repair_qrz_group_if_unchanged(&[other.clone(), pending.clone()], &other)
        .await
        .unwrap());
    assert_eq!(
        store.get_qso("pending-delete").await.unwrap().unwrap(),
        pending
    );
    assert_eq!(store.get_qso("delete-other").await.unwrap().unwrap(), other);
}

#[tokio::test]
async fn repair_is_atomic_and_blocks_unresolved_uploads() {
    let memory = MemoryStorage::new();
    exercise_group_repair(&memory).await;
    exercise_pending_claim_guard(&memory).await;
    exercise_pending_delete_guard(&memory).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("isolated.sqlite");
    let store = SqliteStorageBuilder::new().path(&path).build().unwrap();
    exercise_group_repair(&store).await;
    exercise_pending_claim_guard(&store).await;
    exercise_pending_delete_guard(&store).await;
    drop(store);
    let reopened = SqliteStorageBuilder::new().path(&path).build().unwrap();
    assert!(reopened.get_qso("pending").await.unwrap().is_some());
    assert!(reopened.get_qso("other").await.unwrap().is_some());
}

#[tokio::test]
async fn sqlite_repair_rolls_back_when_victim_delete_fails() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("isolated.sqlite");
    let store = SqliteStorageBuilder::new().path(&path).build().unwrap();
    let keeper = QsoRecord {
        local_id: "keeper".into(),
        qrz_logid: Some("42".into()),
        ..Default::default()
    };
    let victim = QsoRecord {
        local_id: "victim".into(),
        qrz_logid: Some("42".into()),
        notes: Some("preserve".into()),
        ..Default::default()
    };
    store.insert_qso(&keeper).await.unwrap();
    store.insert_qso(&victim).await.unwrap();
    let connection = sqlite::open(&path).unwrap();
    connection.execute("CREATE TRIGGER fail_repair BEFORE DELETE ON qsos WHEN OLD.local_id='victim' BEGIN SELECT RAISE(ABORT, 'test failure'); END").unwrap();
    let mut merged = keeper.clone();
    merged.notes.clone_from(&victim.notes);
    assert!(store
        .repair_qrz_group_if_unchanged(&[keeper.clone(), victim.clone()], &merged)
        .await
        .is_err());
    assert_eq!(store.get_qso("keeper").await.unwrap().unwrap(), keeper);
    assert_eq!(store.get_qso("victim").await.unwrap().unwrap(), victim);
}
