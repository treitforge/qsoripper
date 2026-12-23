//! Numeric QRZ ID collision checks across storage adapters.
#![allow(clippy::unwrap_used)]

use qsoripper_core::proto::qsoripper::domain::QsoRecord;
use qsoripper_core::storage::{CreateSyncProvider, LogbookStore, UploadCompletion};
use qsoripper_storage_memory::MemoryStorage;
use qsoripper_storage_sqlite::SqliteStorageBuilder;

async fn equivalent_ids_are_rejected(
    store: &dyn LogbookStore,
    raw: &str,
    candidate: &str,
    legacy: bool,
) {
    let mut owner = QsoRecord {
        local_id: "owner".into(),
        ..Default::default()
    };
    if legacy {
        owner
            .extra_fields
            .insert("APP_QRZLOG_LOGID".into(), raw.into());
    } else {
        owner.qrz_logid = Some(raw.into());
    }
    store.insert_qso(&owner).await.unwrap();
    let target = QsoRecord {
        local_id: "target".into(),
        ..Default::default()
    };
    store.insert_qso(&target).await.unwrap();
    let claim = store
        .begin_upload_claim("target", CreateSyncProvider::Qrz, None)
        .await
        .unwrap()
        .unwrap();
    assert!(store
        .complete_upload_claim(
            &claim,
            UploadCompletion::Succeeded {
                qrz_logid: Some(candidate.into())
            },
            None
        )
        .await
        .is_err());
    assert!(store
        .get_qso("target")
        .await
        .unwrap()
        .unwrap()
        .qrz_logid
        .is_none());
    assert_eq!(store.list_upload_claims().await.unwrap().len(), 1);
}

#[tokio::test]
async fn equivalent_numeric_ids_keep_the_claim_in_both_stores() {
    for (raw, candidate, legacy) in [
        ("000123", "123", false),
        ("123", "000123", false),
        ("0000", "0", false),
        (
            "000999999999999999999999999999999999",
            "999999999999999999999999999999999",
            false,
        ),
        (" 000123 ", "123", true),
    ] {
        equivalent_ids_are_rejected(&MemoryStorage::new(), raw, candidate, legacy).await;
        equivalent_ids_are_rejected(
            &SqliteStorageBuilder::new().in_memory().build().unwrap(),
            raw,
            candidate,
            legacy,
        )
        .await;
    }
}

#[tokio::test]
async fn equivalent_ids_cannot_finish_concurrently_across_sqlite_connections() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("log.db");
    let first = SqliteStorageBuilder::new().path(&path).build().unwrap();
    let second = SqliteStorageBuilder::new().path(&path).build().unwrap();
    let one = QsoRecord {
        local_id: "one".into(),
        ..Default::default()
    };
    let two = QsoRecord {
        local_id: "two".into(),
        ..Default::default()
    };
    first.insert_qso(&one).await.unwrap();
    second.insert_qso(&two).await.unwrap();
    let first_claim = first
        .begin_upload_claim("one", CreateSyncProvider::Qrz, None)
        .await
        .unwrap()
        .unwrap();
    let second_claim = second
        .begin_upload_claim("two", CreateSyncProvider::Qrz, None)
        .await
        .unwrap()
        .unwrap();
    let (first_result, second_result) = tokio::join!(
        first.complete_upload_claim(
            &first_claim,
            UploadCompletion::Succeeded {
                qrz_logid: Some("000123".into())
            },
            None
        ),
        second.complete_upload_claim(
            &second_claim,
            UploadCompletion::Succeeded {
                qrz_logid: Some("123".into())
            },
            None
        ),
    );
    assert_ne!(first_result.is_ok(), second_result.is_ok());
    assert_eq!(first.list_upload_claims().await.unwrap().len(), 1);
}

#[tokio::test]
async fn numeric_lookup_uses_the_expression_index() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("log.db");
    let store = SqliteStorageBuilder::new().path(&path).build().unwrap();
    store
        .insert_qso(&QsoRecord {
            local_id: "id".into(),
            qrz_logid: Some("000123".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let connection = sqlite::open(&path).unwrap();
    let mut statement = connection.prepare("EXPLAIN QUERY PLAN SELECT record FROM qsos WHERE (CASE WHEN qrz_logid <> '' AND qrz_logid NOT GLOB '*[^0-9]*' THEN COALESCE(NULLIF(ltrim(qrz_logid,'0'),''),'0') ELSE qrz_logid END)='123' AND local_id<>'other'").unwrap();
    assert_eq!(statement.next().unwrap(), sqlite::State::Row);
    assert!(statement
        .read::<String, _>(3)
        .unwrap()
        .contains("idx_qsos_qrz_logid_normalized"));
}
