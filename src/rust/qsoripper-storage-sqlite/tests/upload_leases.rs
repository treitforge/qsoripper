//! Cross-connection upload lease checks.
#![allow(clippy::unwrap_used)]

use qsoripper_core::proto::qsoripper::domain::{LotwSyncStatus, QsoRecord, SyncStatus};
use qsoripper_core::storage::{
    CreateOnceResult, CreateOperation, CreateSyncProvider, LogbookStore, UploadCompletion,
};
use qsoripper_storage_memory::MemoryStorage;
use qsoripper_storage_sqlite::SqliteStorageBuilder;

#[tokio::test]
async fn independent_stores_share_upload_leases_without_blocking_logbook_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.sqlite");
    let first = SqliteStorageBuilder::new().path(&path).build().unwrap();
    let second = SqliteStorageBuilder::new().path(&path).build().unwrap();

    let lease = first
        .try_upload_lease("qso-1", CreateSyncProvider::Qrz)
        .await
        .unwrap()
        .unwrap();
    assert!(second
        .try_upload_lease("qso-1", CreateSyncProvider::Qrz)
        .await
        .unwrap()
        .is_none());

    let qso = qsoripper_core::proto::qsoripper::domain::QsoRecord {
        local_id: "unrelated".into(),
        ..Default::default()
    };
    second.insert_qso(&qso).await.unwrap();
    assert!(second.get_qso("unrelated").await.unwrap().is_some());

    drop(lease);
    assert!(second
        .try_upload_lease("qso-1", CreateSyncProvider::Qrz)
        .await
        .unwrap()
        .is_some());
}

#[cfg(unix)]
#[tokio::test]
async fn symbolic_link_aliases_share_the_same_upload_lease() {
    let dir = tempfile::tempdir().unwrap();
    let actual = dir.path().join("actual.sqlite");
    let alias = dir.path().join("alias.sqlite");
    let first = SqliteStorageBuilder::new().path(&actual).build().unwrap();
    std::os::unix::fs::symlink(&actual, &alias).unwrap();
    let second = SqliteStorageBuilder::new().path(&alias).build().unwrap();
    let lease = first
        .try_upload_lease("qso-alias", CreateSyncProvider::Qrz)
        .await
        .unwrap()
        .unwrap();
    assert!(second
        .try_upload_lease("qso-alias", CreateSyncProvider::Qrz)
        .await
        .unwrap()
        .is_none());
    drop(lease);
    assert!(second
        .try_upload_lease("qso-alias", CreateSyncProvider::Qrz)
        .await
        .unwrap()
        .is_some());
}

async fn claim_lifecycle(store: &dyn LogbookStore) {
    let identity = store.logbook_identity().await.unwrap();
    let qso = QsoRecord {
        local_id: "qso-claim-test".into(),
        worked_callsign: "K7TST".into(),
        sync_status: SyncStatus::LocalOnly.into(),
        ..Default::default()
    };
    let operation = CreateOperation {
        operation_id: "operation-1".into(),
        request_digest: vec![1],
        local_id: qso.local_id.clone(),
        qrz_sync_state: 2,
        lotw_sync_state: 2,
        qrz_logid: None,
    };
    assert!(matches!(
        store
            .create_qso_once(&identity, &operation, &qso)
            .await
            .unwrap(),
        CreateOnceResult::Inserted(_)
    ));
    assert_eq!(store.list_upload_claims().await.unwrap().len(), 2);
    assert!(store
        .begin_upload_claim(&qso.local_id, CreateSyncProvider::Qrz, None)
        .await
        .unwrap()
        .is_none());
    let claim = store
        .begin_upload_claim(&qso.local_id, CreateSyncProvider::Qrz, Some("operation-1"))
        .await
        .unwrap()
        .unwrap();
    assert!(store
        .complete_upload_claim(&claim, UploadCompletion::Unknown, None)
        .await
        .unwrap());
    assert!(store
        .begin_upload_claim(&qso.local_id, CreateSyncProvider::Qrz, Some("operation-1"))
        .await
        .unwrap()
        .is_none());
    assert!(store
        .complete_upload_claim(&claim, UploadCompletion::NotSent, Some(2))
        .await
        .unwrap());
    assert!(!store
        .complete_upload_claim(&claim, UploadCompletion::NotSent, Some(2))
        .await
        .unwrap());
    let lotw = store
        .begin_upload_claim(&qso.local_id, CreateSyncProvider::Lotw, Some("operation-1"))
        .await
        .unwrap()
        .unwrap();
    let mut changed = store.get_qso(&qso.local_id).await.unwrap().unwrap();
    changed.worked_callsign = "K7NEW".into();
    changed.deleted_at = Some(prost_types::Timestamp {
        seconds: 1,
        nanos: 0,
    });
    assert!(store.update_qso(&changed).await.unwrap());
    assert!(store
        .complete_upload_claim(
            &lotw,
            UploadCompletion::Succeeded { qrz_logid: None },
            Some(1)
        )
        .await
        .unwrap());
    let current = store.get_qso(&qso.local_id).await.unwrap().unwrap();
    assert_eq!(current.worked_callsign, "K7NEW");
    assert_eq!(current.lotw_sync_status, LotwSyncStatus::Modified as i32);
    assert!(!current.pending_remote_delete);
}

#[tokio::test]
async fn claims_are_atomic_in_memory_and_sqlite() {
    claim_lifecycle(&MemoryStorage::new()).await;
    claim_lifecycle(&SqliteStorageBuilder::new().in_memory().build().unwrap()).await;
}

#[tokio::test]
async fn completed_uploads_are_not_claimed_from_stale_snapshots() {
    let stores: Vec<Box<dyn LogbookStore>> = vec![
        Box::new(MemoryStorage::new()),
        Box::new(SqliteStorageBuilder::new().in_memory().build().unwrap()),
    ];
    for store in stores {
        let qso = QsoRecord {
            local_id: "synced".into(),
            sync_status: SyncStatus::Synced.into(),
            lotw_sync_status: LotwSyncStatus::Uploaded.into(),
            ..Default::default()
        };
        store.insert_qso(&qso).await.unwrap();
        for provider in [CreateSyncProvider::Qrz, CreateSyncProvider::Lotw] {
            assert!(store
                .begin_upload_claim(&qso.local_id, provider, None)
                .await
                .unwrap()
                .is_none());
        }
    }
}

#[tokio::test]
async fn original_create_rechecks_current_qso_before_sending() {
    let stores: Vec<Box<dyn LogbookStore>> = vec![
        Box::new(MemoryStorage::new()),
        Box::new(SqliteStorageBuilder::new().in_memory().build().unwrap()),
    ];
    for store in stores {
        let identity = store.logbook_identity().await.unwrap();
        let qso = QsoRecord {
            local_id: "refresh".into(),
            worked_callsign: "K7OLD".into(),
            ..Default::default()
        };
        let operation = CreateOperation {
            operation_id: "create-refresh".into(),
            request_digest: vec![1],
            local_id: qso.local_id.clone(),
            qrz_sync_state: 2,
            lotw_sync_state: 2,
            qrz_logid: None,
        };
        store
            .create_qso_once(&identity, &operation, &qso)
            .await
            .unwrap();
        let mut changed = qso.clone();
        changed.worked_callsign = "K7NEW".into();
        store.update_qso(&changed).await.unwrap();
        let claim = store
            .begin_upload_claim("refresh", CreateSyncProvider::Qrz, Some("create-refresh"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claim.attempted_qso.worked_callsign, "K7NEW");
        changed.deleted_at = Some(prost_types::Timestamp {
            seconds: 2,
            nanos: 0,
        });
        store.update_qso(&changed).await.unwrap();
        assert!(store
            .begin_upload_claim("refresh", CreateSyncProvider::Lotw, Some("create-refresh"))
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .get_create_operation("create-refresh")
                .await
                .unwrap()
                .unwrap()
                .lotw_sync_state,
            5
        );
        assert_eq!(store.list_upload_claims().await.unwrap().len(), 2);
        assert!(store
            .purge_deleted_qsos(&["refresh".into()], None)
            .await
            .is_err());
    }
}

#[tokio::test]
async fn provider_metadata_does_not_count_as_an_operator_edit() {
    let stores: Vec<Box<dyn LogbookStore>> = vec![
        Box::new(MemoryStorage::new()),
        Box::new(SqliteStorageBuilder::new().in_memory().build().unwrap()),
    ];
    for store in stores {
        let qso = QsoRecord {
            local_id: "metadata".into(),
            worked_callsign: "K7TST".into(),
            ..Default::default()
        };
        store.insert_qso(&qso).await.unwrap();
        let claim = store
            .begin_upload_claim("metadata", CreateSyncProvider::Lotw, None)
            .await
            .unwrap()
            .unwrap();
        let mut changed = qso.clone();
        changed.qrz_logid = Some("123".into());
        changed.sync_status = SyncStatus::Synced.into();
        store.update_qso(&changed).await.unwrap();
        store
            .complete_upload_claim(
                &claim,
                UploadCompletion::Succeeded { qrz_logid: None },
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .get_qso("metadata")
                .await
                .unwrap()
                .unwrap()
                .lotw_sync_status,
            LotwSyncStatus::Uploaded as i32
        );
    }
}

async fn duplicate_qrz_ids_are_rejected(
    store: &dyn LogbookStore,
    alias: Option<&str>,
    audit: Option<i32>,
    deleted: bool,
) {
    let mut existing = QsoRecord {
        local_id: "existing-id".into(),
        worked_callsign: "K7OLD".into(),
        ..Default::default()
    };
    if let Some(key) = alias {
        existing.extra_fields.insert(key.into(), " 12345 ".into());
    } else {
        existing.qrz_logid = Some("12345".into());
    }
    if deleted {
        existing.deleted_at = Some(prost_types::Timestamp {
            seconds: 3,
            nanos: 0,
        });
    }
    store.insert_qso(&existing).await.unwrap();
    let candidate = QsoRecord {
        local_id: "candidate-id".into(),
        worked_callsign: "K7NEW".into(),
        ..Default::default()
    };
    store.insert_qso(&candidate).await.unwrap();
    let claim = store
        .begin_upload_claim(&candidate.local_id, CreateSyncProvider::Qrz, None)
        .await
        .unwrap()
        .unwrap();
    assert!(store
        .complete_upload_claim(
            &claim,
            UploadCompletion::Succeeded {
                qrz_logid: Some("12345".into())
            },
            audit
        )
        .await
        .is_err());
    assert!(store
        .get_qso(&candidate.local_id)
        .await
        .unwrap()
        .unwrap()
        .qrz_logid
        .is_none());
    assert_eq!(store.list_upload_claims().await.unwrap().len(), 1);
    assert!(store.get_qso(&existing.local_id).await.unwrap().is_some());
    assert!(store
        .complete_upload_claim(
            &claim,
            UploadCompletion::Succeeded {
                qrz_logid: Some("67890".into())
            },
            audit
        )
        .await
        .unwrap());
}

#[tokio::test]
async fn duplicate_qrz_ids_leave_upload_claim_unresolved() {
    for alias in [None, Some("APP_QRZLOG_LOGID"), Some("APP_QRZ_LOGID")] {
        for audit in [None, Some(1)] {
            for deleted in [false, true] {
                duplicate_qrz_ids_are_rejected(&MemoryStorage::new(), alias, audit, deleted).await;
                duplicate_qrz_ids_are_rejected(
                    &SqliteStorageBuilder::new().in_memory().build().unwrap(),
                    alias,
                    audit,
                    deleted,
                )
                .await;
            }
        }
    }
}

async fn known_duplicate_id_is_rejected_before_claim(
    store: &dyn LogbookStore,
    alias: bool,
    create_owner: bool,
) {
    let mut existing = QsoRecord {
        local_id: "existing-preflight".into(),
        ..Default::default()
    };
    if alias {
        existing
            .extra_fields
            .insert("APP_QRZLOG_LOGID".into(), "12345".into());
    } else {
        existing.qrz_logid = Some("12345".into());
    }
    existing.deleted_at = Some(prost_types::Timestamp {
        seconds: 3,
        nanos: 0,
    });
    store.insert_qso(&existing).await.unwrap();
    let mut candidate = QsoRecord {
        local_id: "candidate-preflight".into(),
        qrz_logid: Some("12345".into()),
        sync_status: SyncStatus::Modified.into(),
        ..Default::default()
    };
    let operation_id = if create_owner {
        candidate.qrz_logid = None;
        let operation = CreateOperation {
            operation_id: "preflight-operation".into(),
            request_digest: vec![1],
            local_id: candidate.local_id.clone(),
            qrz_sync_state: 2,
            lotw_sync_state: 1,
            qrz_logid: None,
        };
        let identity = store.logbook_identity().await.unwrap();
        store
            .create_qso_once(&identity, &operation, &candidate)
            .await
            .unwrap();
        candidate.qrz_logid = Some("12345".into());
        store.update_qso(&candidate).await.unwrap();
        Some("preflight-operation")
    } else {
        store.insert_qso(&candidate).await.unwrap();
        None
    };
    assert!(store
        .begin_upload_claim(&candidate.local_id, CreateSyncProvider::Qrz, operation_id)
        .await
        .is_err());
    assert_eq!(
        store.list_upload_claims().await.unwrap().len(),
        usize::from(create_owner)
    );
    assert_eq!(
        store
            .get_qso(&candidate.local_id)
            .await
            .unwrap()
            .unwrap()
            .qrz_logid
            .as_deref(),
        Some("12345")
    );
}

#[tokio::test]
async fn known_qrz_id_preflight_covers_legacy_and_create_claims() {
    for alias in [false, true] {
        for create_owner in [false, true] {
            known_duplicate_id_is_rejected_before_claim(&MemoryStorage::new(), alias, create_owner)
                .await;
            known_duplicate_id_is_rejected_before_claim(
                &SqliteStorageBuilder::new().in_memory().build().unwrap(),
                alias,
                create_owner,
            )
            .await;
        }
    }
}

#[tokio::test]
async fn empty_qrz_id_is_absent_but_whitespace_id_is_invalid() {
    for store in [
        Box::new(MemoryStorage::new()) as Box<dyn LogbookStore>,
        Box::new(SqliteStorageBuilder::new().in_memory().build().unwrap()),
    ] {
        let empty = QsoRecord {
            local_id: "empty-id".into(),
            qrz_logid: Some(String::new()),
            ..Default::default()
        };
        let blank = QsoRecord {
            local_id: "blank-id".into(),
            qrz_logid: Some(" \t".into()),
            ..Default::default()
        };
        store.insert_qso(&empty).await.unwrap();
        store.insert_qso(&blank).await.unwrap();
        assert!(store
            .begin_upload_claim("empty-id", CreateSyncProvider::Qrz, None)
            .await
            .unwrap()
            .is_some());
        assert!(store
            .begin_upload_claim("blank-id", CreateSyncProvider::Qrz, None)
            .await
            .is_err());
    }
}

#[tokio::test]
async fn invalid_provider_id_keeps_claim_unresolved() {
    for store in [
        Box::new(MemoryStorage::new()) as Box<dyn LogbookStore>,
        Box::new(SqliteStorageBuilder::new().in_memory().build().unwrap()),
    ] {
        let qso = QsoRecord {
            local_id: "invalid-result".into(),
            ..Default::default()
        };
        store.insert_qso(&qso).await.unwrap();
        let claim = store
            .begin_upload_claim(&qso.local_id, CreateSyncProvider::Qrz, None)
            .await
            .unwrap()
            .unwrap();
        for id in ["1,REPLACE", "1:2", " \t"] {
            assert!(store
                .complete_upload_claim(
                    &claim,
                    UploadCompletion::Succeeded {
                        qrz_logid: Some(id.into())
                    },
                    None
                )
                .await
                .is_err());
            assert_eq!(store.list_upload_claims().await.unwrap().len(), 1);
            assert!(store
                .get_qso(&qso.local_id)
                .await
                .unwrap()
                .unwrap()
                .qrz_logid
                .is_none());
        }
    }
}

async fn qrz_download_cas_observes_claims(store: &dyn LogbookStore) {
    let qso = QsoRecord {
        local_id: "download-guard".into(),
        ..Default::default()
    };
    store.insert_qso(&qso).await.unwrap();
    let mut remote = qso.clone();
    remote.qrz_logid = Some("remote-1".into());
    remote.sync_status = SyncStatus::Synced.into();
    let lotw = store
        .begin_upload_claim(&qso.local_id, CreateSyncProvider::Lotw, None)
        .await
        .unwrap()
        .unwrap();
    assert!(store
        .update_qso_if_unchanged_and_no_qrz_claim(&qso, &remote)
        .await
        .unwrap());
    store
        .complete_upload_claim(&lotw, UploadCompletion::NotSent, None)
        .await
        .unwrap();

    let mut modified = remote.clone();
    modified.sync_status = SyncStatus::Modified.into();
    store.update_qso(&modified).await.unwrap();
    let claim = store
        .begin_upload_claim(&qso.local_id, CreateSyncProvider::Qrz, None)
        .await
        .unwrap()
        .unwrap();
    let mut replacement = modified.clone();
    replacement.comment = Some("remote data".into());
    assert!(!store
        .update_qso_if_unchanged_and_no_qrz_claim(&modified, &replacement)
        .await
        .unwrap());
    assert_eq!(
        store.get_qso(&qso.local_id).await.unwrap().unwrap(),
        modified
    );
    store
        .complete_upload_claim(&claim, UploadCompletion::NotSent, None)
        .await
        .unwrap();
    assert!(store
        .update_qso_if_unchanged_and_no_qrz_claim(&modified, &replacement)
        .await
        .unwrap());
    let owner = QsoRecord {
        local_id: "other-owner".into(),
        qrz_logid: Some("other-id".into()),
        ..Default::default()
    };
    store.insert_qso(&owner).await.unwrap();
    let mut conflicting = replacement.clone();
    conflicting.qrz_logid = Some("other-id".into());
    assert!(store
        .update_qso_if_unchanged_and_no_qrz_claim(&replacement, &conflicting)
        .await
        .is_err());
    assert_eq!(
        store.get_qso(&qso.local_id).await.unwrap().unwrap(),
        replacement
    );
}

#[tokio::test]
async fn qrz_download_guard_blocks_only_matching_provider_claims() {
    qrz_download_cas_observes_claims(&MemoryStorage::new()).await;
    qrz_download_cas_observes_claims(&SqliteStorageBuilder::new().in_memory().build().unwrap())
        .await;
}

#[tokio::test]
async fn duplicate_id_rejection_survives_sqlite_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("claims.sqlite");
    let store = SqliteStorageBuilder::new().path(&path).build().unwrap();
    let existing = QsoRecord {
        local_id: "existing".into(),
        qrz_logid: Some("12345".into()),
        ..Default::default()
    };
    let candidate = QsoRecord {
        local_id: "candidate".into(),
        ..Default::default()
    };
    store.insert_qso(&existing).await.unwrap();
    store.insert_qso(&candidate).await.unwrap();
    let claim = store
        .begin_upload_claim(&candidate.local_id, CreateSyncProvider::Qrz, None)
        .await
        .unwrap()
        .unwrap();
    assert!(store
        .complete_upload_claim(
            &claim,
            UploadCompletion::Succeeded {
                qrz_logid: Some("12345".into())
            },
            Some(1)
        )
        .await
        .is_err());
    drop(store);
    let reopened = SqliteStorageBuilder::new().path(&path).build().unwrap();
    assert_eq!(reopened.list_upload_claims().await.unwrap().len(), 1);
    assert!(reopened
        .get_qso("candidate")
        .await
        .unwrap()
        .unwrap()
        .qrz_logid
        .is_none());
    assert_eq!(
        reopened
            .get_qso("existing")
            .await
            .unwrap()
            .unwrap()
            .qrz_logid
            .as_deref(),
        Some("12345")
    );
}

#[tokio::test]
async fn qrz_id_may_remain_linked_to_its_own_qso() {
    for store in [
        Box::new(MemoryStorage::new()) as Box<dyn LogbookStore>,
        Box::new(SqliteStorageBuilder::new().in_memory().build().unwrap()),
    ] {
        let qso = QsoRecord {
            local_id: "self".into(),
            qrz_logid: Some("12345".into()),
            sync_status: SyncStatus::Modified.into(),
            ..Default::default()
        };
        store.insert_qso(&qso).await.unwrap();
        let claim = store
            .begin_upload_claim("self", CreateSyncProvider::Qrz, None)
            .await
            .unwrap()
            .unwrap();
        assert!(store
            .complete_upload_claim(
                &claim,
                UploadCompletion::Succeeded {
                    qrz_logid: Some("12345".into())
                },
                None
            )
            .await
            .unwrap());
    }
}

#[tokio::test]
async fn legacy_id_candidates_use_a_maintained_partial_index() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("indexed.sqlite");
    let store = SqliteStorageBuilder::new().path(&path).build().unwrap();
    let connection = sqlite::Connection::open_thread_safe(&path).unwrap();
    let mut plan = connection.prepare("EXPLAIN QUERY PLAN SELECT record FROM qsos INDEXED BY idx_qsos_legacy_qrz_candidates WHERE (instr(record,X'4150505F51525A4C4F475F4C4F474944')>0 OR instr(record,X'4150505F51525A5F4C4F474944')>0) AND local_id<>'current'").unwrap();
    let mut details = Vec::new();
    while plan.next().unwrap() == sqlite::State::Row {
        details.push(plan.read::<String, _>(3).unwrap());
    }
    assert!(
        details
            .iter()
            .any(|line| line.contains("idx_qsos_legacy_qrz_candidates")),
        "{details:?}"
    );
    drop(plan);
    drop(connection);

    let mut existing = QsoRecord {
        local_id: "legacy".into(),
        ..Default::default()
    };
    store.insert_qso(&existing).await.unwrap();
    let candidate = QsoRecord {
        local_id: "new".into(),
        ..Default::default()
    };
    store.insert_qso(&candidate).await.unwrap();
    existing
        .extra_fields
        .insert("APP_QRZLOG_LOGID".into(), "42".into());
    store.update_qso(&existing).await.unwrap();
    let claim = store
        .begin_upload_claim("new", CreateSyncProvider::Qrz, None)
        .await
        .unwrap()
        .unwrap();
    assert!(store
        .complete_upload_claim(
            &claim,
            UploadCompletion::Succeeded {
                qrz_logid: Some("42".into())
            },
            None
        )
        .await
        .is_err());
    existing.extra_fields.clear();
    store.update_qso(&existing).await.unwrap();
    assert!(store
        .complete_upload_claim(
            &claim,
            UploadCompletion::Succeeded {
                qrz_logid: Some("42".into())
            },
            None
        )
        .await
        .unwrap());
    drop(store);
    let reopened = SqliteStorageBuilder::new().path(&path).build().unwrap();
    assert_eq!(
        reopened
            .get_qso("new")
            .await
            .unwrap()
            .unwrap()
            .qrz_logid
            .as_deref(),
        Some("42")
    );
}

#[tokio::test]
async fn memory_id_index_tracks_alias_updates_and_deletes() {
    let store = MemoryStorage::new();
    let mut existing = QsoRecord {
        local_id: "existing".into(),
        ..Default::default()
    };
    existing
        .extra_fields
        .insert("APP_QRZ_LOGID".into(), " 42 ".into());
    store.insert_qso(&existing).await.unwrap();
    let candidate = QsoRecord {
        local_id: "candidate".into(),
        ..Default::default()
    };
    store.insert_qso(&candidate).await.unwrap();
    let claim = store
        .begin_upload_claim("candidate", CreateSyncProvider::Qrz, None)
        .await
        .unwrap()
        .unwrap();
    assert!(store
        .complete_upload_claim(
            &claim,
            UploadCompletion::Succeeded {
                qrz_logid: Some("42".into())
            },
            None
        )
        .await
        .is_err());
    existing.extra_fields.clear();
    store.update_qso(&existing).await.unwrap();
    assert!(store
        .complete_upload_claim(
            &claim,
            UploadCompletion::Succeeded {
                qrz_logid: Some("42".into())
            },
            None
        )
        .await
        .unwrap());
    assert!(store.delete_qso("candidate").await.unwrap());
    let next = QsoRecord {
        local_id: "next".into(),
        ..Default::default()
    };
    store.insert_qso(&next).await.unwrap();
    let next_claim = store
        .begin_upload_claim("next", CreateSyncProvider::Qrz, None)
        .await
        .unwrap()
        .unwrap();
    assert!(store
        .complete_upload_claim(
            &next_claim,
            UploadCompletion::Succeeded {
                qrz_logid: Some("42".into())
            },
            None
        )
        .await
        .unwrap());
}

async fn competing_claims_cannot_assign_the_same_qrz_id(
    first: std::sync::Arc<dyn LogbookStore>,
    second: std::sync::Arc<dyn LogbookStore>,
) {
    first
        .insert_qso(&QsoRecord {
            local_id: "first".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    first
        .insert_qso(&QsoRecord {
            local_id: "second".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let first_claim = first
        .begin_upload_claim("first", CreateSyncProvider::Qrz, None)
        .await
        .unwrap()
        .unwrap();
    let second_claim = second
        .begin_upload_claim("second", CreateSyncProvider::Qrz, None)
        .await
        .unwrap()
        .unwrap();
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(2));
    let left_barrier = barrier.clone();
    let first_task = tokio::spawn(async move {
        left_barrier.wait().await;
        first
            .complete_upload_claim(
                &first_claim,
                UploadCompletion::Succeeded {
                    qrz_logid: Some("shared-id".into()),
                },
                None,
            )
            .await
    });
    let second_task = tokio::spawn(async move {
        barrier.wait().await;
        second
            .complete_upload_claim(
                &second_claim,
                UploadCompletion::Succeeded {
                    qrz_logid: Some("shared-id".into()),
                },
                None,
            )
            .await
    });
    let results = [first_task.await.unwrap(), second_task.await.unwrap()];
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, Ok(true)))
            .count(),
        1
    );
    assert_eq!(results.iter().filter(|result| result.is_err()).count(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_qrz_completions_choose_one_owner() {
    let memory = std::sync::Arc::new(MemoryStorage::new());
    competing_claims_cannot_assign_the_same_qrz_id(memory.clone(), memory).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("concurrent.sqlite");
    let first = std::sync::Arc::new(SqliteStorageBuilder::new().path(&path).build().unwrap());
    let second = std::sync::Arc::new(SqliteStorageBuilder::new().path(&path).build().unwrap());
    competing_claims_cannot_assign_the_same_qrz_id(first, second).await;
}
