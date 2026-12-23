//! Isolated durable idempotent creation tests.
#![allow(clippy::unwrap_used)]

use qsoripper_core::proto::qsoripper::domain::QsoRecord;
use qsoripper_core::storage::{
    CreateOnceResult, CreateOperation, CreateSyncProvider, LogbookStore,
};
use qsoripper_storage_sqlite::SqliteStorageBuilder;

#[tokio::test]
async fn unresolved_sync_survives_reopen_and_is_scoped_to_provider() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("test.db");
    let store = SqliteStorageBuilder::new().path(&path).build().unwrap();
    let identity = store.logbook_identity().await.unwrap();
    let mut op = CreateOperation {
        operation_id: "op".into(),
        request_digest: vec![1],
        local_id: "id".into(),
        qrz_sync_state: 2,
        lotw_sync_state: 5,
        qrz_logid: None,
    };
    let qso = QsoRecord {
        local_id: "id".into(),
        ..Default::default()
    };
    store.create_qso_once(&identity, &op, &qso).await.unwrap();
    drop(store);
    let reopened = SqliteStorageBuilder::new().path(&path).build().unwrap();
    assert!(reopened
        .has_unresolved_create_sync("id", CreateSyncProvider::Qrz)
        .await
        .unwrap());
    assert!(reopened
        .has_unresolved_create_sync("id", CreateSyncProvider::Lotw)
        .await
        .unwrap());
    assert!(!reopened
        .has_unresolved_create_sync("other", CreateSyncProvider::Qrz)
        .await
        .unwrap());
    op.qrz_sync_state = 3;
    op.lotw_sync_state = 4;
    reopened.complete_create_operation(&op).await.unwrap();
    assert!(!reopened
        .has_unresolved_create_sync("id", CreateSyncProvider::Qrz)
        .await
        .unwrap());
    assert!(!reopened
        .has_unresolved_create_sync("id", CreateSyncProvider::Lotw)
        .await
        .unwrap());
}

#[tokio::test]
async fn journal_never_retains_remote_id() {
    let directory = tempfile::tempdir().unwrap();
    let store = SqliteStorageBuilder::new()
        .path(directory.path().join("test.db"))
        .build()
        .unwrap();
    let identity = store.logbook_identity().await.unwrap();
    let operation = CreateOperation {
        operation_id: "operation".into(),
        request_digest: vec![1],
        local_id: "id".into(),
        qrz_sync_state: 1,
        lotw_sync_state: 1,
        qrz_logid: Some("remote".into()),
    };
    let qso = QsoRecord {
        local_id: "id".into(),
        ..Default::default()
    };
    store
        .create_qso_once(&identity, &operation, &qso)
        .await
        .unwrap();
    store.complete_create_operation(&operation).await.unwrap();
    store.delete_qso("id").await.unwrap();
    assert!(store
        .get_create_operation("operation")
        .await
        .unwrap()
        .unwrap()
        .qrz_logid
        .is_none());
}

#[tokio::test]
async fn sqlite_identity_and_journal_survive_reopen_and_purge() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("test.db");
    let store = SqliteStorageBuilder::new().path(&path).build().unwrap();
    let identity = store.logbook_identity().await.unwrap();
    let operation = CreateOperation {
        operation_id: "op".into(),
        request_digest: vec![1, 2],
        local_id: "id".into(),
        qrz_sync_state: 1,
        lotw_sync_state: 1,
        qrz_logid: None,
    };
    let qso = QsoRecord {
        local_id: "id".into(),
        ..Default::default()
    };
    assert!(matches!(
        store
            .create_qso_once(&identity, &operation, &qso)
            .await
            .unwrap(),
        CreateOnceResult::Inserted(_)
    ));
    store.delete_qso("id").await.unwrap();
    drop(store);
    let reopened = SqliteStorageBuilder::new().path(&path).build().unwrap();
    assert_eq!(reopened.logbook_identity().await.unwrap(), identity);
    assert!(matches!(
        reopened
            .create_qso_once(&identity, &operation, &qso)
            .await
            .unwrap(),
        CreateOnceResult::Replayed(_)
    ));
    assert!(reopened.get_qso("id").await.unwrap().is_none());
    let mut different = operation.clone();
    different.request_digest.push(3);
    assert_eq!(
        reopened
            .create_qso_once(&identity, &different, &qso)
            .await
            .unwrap(),
        CreateOnceResult::DifferentRequest
    );
    assert_eq!(
        reopened
            .create_qso_once("bad", &operation, &qso)
            .await
            .unwrap(),
        CreateOnceResult::WrongLogbook
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn separate_connections_commit_only_one_operation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("race.db");
    let first = std::sync::Arc::new(SqliteStorageBuilder::new().path(&path).build().unwrap());
    let second = std::sync::Arc::new(SqliteStorageBuilder::new().path(&path).build().unwrap());
    let identity = first.logbook_identity().await.unwrap();
    assert_eq!(identity, second.logbook_identity().await.unwrap());
    let operation = CreateOperation {
        operation_id: "same".into(),
        request_digest: vec![4],
        local_id: "a".into(),
        qrz_sync_state: 1,
        lotw_sync_state: 1,
        qrz_logid: None,
    };
    let mut alternate = operation.clone();
    alternate.local_id = "b".into();
    let qso_a = QsoRecord {
        local_id: "a".into(),
        ..Default::default()
    };
    let qso_b = QsoRecord {
        local_id: "b".into(),
        ..Default::default()
    };
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(2));
    let first_identity = identity.clone();
    let first_barrier = barrier.clone();
    let left = tokio::spawn(async move {
        first_barrier.wait().await;
        first
            .create_qso_once(&first_identity, &operation, &qso_a)
            .await
            .unwrap()
    });
    let right = tokio::spawn(async move {
        barrier.wait().await;
        second
            .create_qso_once(&identity, &alternate, &qso_b)
            .await
            .unwrap()
    });
    let (left, right) = (left.await.unwrap(), right.await.unwrap());
    assert!(matches!(
        (&left, &right),
        (CreateOnceResult::Inserted(_), CreateOnceResult::Replayed(_))
            | (CreateOnceResult::Replayed(_), CreateOnceResult::Inserted(_))
    ));
}
