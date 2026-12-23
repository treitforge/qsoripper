//! Isolated idempotent creation tests.
#![allow(clippy::unwrap_used)]

use qsoripper_core::proto::qsoripper::domain::QsoRecord;
use qsoripper_core::storage::{
    CreateOnceResult, CreateOperation, CreateSyncProvider, LogbookStore, UploadCompletion,
};
use qsoripper_storage_memory::MemoryStorage;

#[tokio::test]
async fn unresolved_sync_checks_all_operations_when_local_id_is_reused() {
    let store = MemoryStorage::new();
    let identity = store.logbook_identity().await.unwrap();
    let first = CreateOperation {
        operation_id: "first".into(),
        request_digest: vec![1],
        local_id: "id".into(),
        qrz_sync_state: 2,
        lotw_sync_state: 1,
        qrz_logid: None,
    };
    let qso = QsoRecord {
        local_id: "id".into(),
        ..Default::default()
    };
    store
        .create_qso_once(&identity, &first, &qso)
        .await
        .unwrap();
    assert!(store.delete_qso("id").await.is_err());
    let first_claim = store.list_upload_claims().await.unwrap().remove(0);
    assert!(store
        .complete_upload_claim(&first_claim, UploadCompletion::NotSent, Some(2))
        .await
        .unwrap());
    store.delete_qso("id").await.unwrap();
    let mut second = first.clone();
    second.operation_id = "second".into();
    second.request_digest = vec![2];
    second.qrz_sync_state = 3;
    second.lotw_sync_state = 2;
    store
        .create_qso_once(&identity, &second, &qso)
        .await
        .unwrap();
    let mut rejected = first.clone();
    rejected.operation_id = "rejected".into();
    store.reject_qso_once(&identity, &rejected).await.unwrap();

    assert!(!store
        .has_unresolved_create_sync("id", CreateSyncProvider::Qrz)
        .await
        .unwrap());
    assert!(store
        .has_unresolved_create_sync("id", CreateSyncProvider::Lotw)
        .await
        .unwrap());
    let second_claim = store.list_upload_claims().await.unwrap().remove(0);
    assert!(store
        .complete_upload_claim(&second_claim, UploadCompletion::NotSent, Some(2))
        .await
        .unwrap());
    assert!(!store
        .has_unresolved_create_sync("id", CreateSyncProvider::Lotw)
        .await
        .unwrap());
    assert!(!store
        .has_unresolved_create_sync("other", CreateSyncProvider::Qrz)
        .await
        .unwrap());
}

#[tokio::test]
async fn unresolved_sync_is_scoped_to_qso_and_provider() {
    let store = MemoryStorage::new();
    let identity = store.logbook_identity().await.unwrap();
    let mut op = CreateOperation {
        operation_id: "op".into(),
        request_digest: vec![1],
        local_id: "id".into(),
        qrz_sync_state: 2,
        lotw_sync_state: 1,
        qrz_logid: None,
    };
    let qso = QsoRecord {
        local_id: "id".into(),
        ..Default::default()
    };
    store.create_qso_once(&identity, &op, &qso).await.unwrap();
    assert!(store
        .has_unresolved_create_sync("id", CreateSyncProvider::Qrz)
        .await
        .unwrap());
    assert!(!store
        .has_unresolved_create_sync("id", CreateSyncProvider::Lotw)
        .await
        .unwrap());
    assert!(!store
        .has_unresolved_create_sync("other", CreateSyncProvider::Qrz)
        .await
        .unwrap());
    op.qrz_sync_state = 3;
    op.lotw_sync_state = 5;
    store.complete_create_operation(&op).await.unwrap();
    assert!(!store
        .has_unresolved_create_sync("id", CreateSyncProvider::Qrz)
        .await
        .unwrap());
    assert!(store
        .has_unresolved_create_sync("id", CreateSyncProvider::Lotw)
        .await
        .unwrap());
    op.lotw_sync_state = 4;
    store.complete_create_operation(&op).await.unwrap();
    assert!(!store
        .has_unresolved_create_sync("id", CreateSyncProvider::Lotw)
        .await
        .unwrap());
}

#[tokio::test]
async fn journal_never_retains_remote_id() {
    let store = MemoryStorage::new();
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
async fn concurrent_same_operation_creates_only_one_qso_and_survives_purge() {
    let store = MemoryStorage::new();
    let identity = store.logbook_identity().await.unwrap();
    let operation = CreateOperation {
        operation_id: "operation".into(),
        request_digest: vec![1, 2],
        local_id: "first".into(),
        qrz_sync_state: 1,
        lotw_sync_state: 1,
        qrz_logid: None,
    };
    let first = QsoRecord {
        local_id: "first".into(),
        ..Default::default()
    };
    let second = QsoRecord {
        local_id: "second".into(),
        ..Default::default()
    };
    let mut other = operation.clone();
    other.local_id = "second".into();
    let (a, b) = tokio::join!(
        store.create_qso_once(&identity, &operation, &first),
        store.create_qso_once(&identity, &other, &second)
    );
    assert!(matches!(
        (&a, &b),
        (
            Ok(CreateOnceResult::Inserted(_)),
            Ok(CreateOnceResult::Replayed(_))
        ) | (
            Ok(CreateOnceResult::Replayed(_)),
            Ok(CreateOnceResult::Inserted(_))
        )
    ));
    let recorded = store
        .get_create_operation("operation")
        .await
        .unwrap()
        .unwrap();
    assert!(store.get_qso(&recorded.local_id).await.unwrap().is_some());
    store.delete_qso(&recorded.local_id).await.unwrap();
    assert!(matches!(
        store
            .create_qso_once(&identity, &operation, &first)
            .await
            .unwrap(),
        CreateOnceResult::Replayed(_)
    ));
    assert!(store.get_qso(&recorded.local_id).await.unwrap().is_none());
    let mut changed = operation.clone();
    changed.request_digest.push(9);
    assert_eq!(
        store
            .create_qso_once(&identity, &changed, &first)
            .await
            .unwrap(),
        CreateOnceResult::DifferentRequest
    );
    assert_eq!(
        store
            .create_qso_once("different", &operation, &first)
            .await
            .unwrap(),
        CreateOnceResult::WrongLogbook
    );
}
