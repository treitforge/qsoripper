//! Producer identity, replay, and local edit safety on both storage adapters.

use std::sync::Arc;

use qsoripper_core::adif::{parse_adi_qsos, serialize_adi_qsos};
use qsoripper_core::application::logbook::{AdifImportSummary, LogbookEngine};
use qsoripper_core::domain::import::ImportKey;
use qsoripper_core::proto::qsoripper::domain::QsoRecord;
use qsoripper_core::storage::EngineStorage;
use qsoripper_storage_memory::MemoryStorage;
use qsoripper_storage_sqlite::SqliteStorageBuilder;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;
const UUID: &str = "FB443E8E-F4F5-472E-8CCD-0EBBE404AC09";
const FIELD: &str = "APP_POTACAT_UUID";

async fn import(
    engine: &LogbookEngine,
    call: &str,
    uuid: &str,
    comment: &str,
    refresh: bool,
) -> TestResult<AdifImportSummary> {
    let adif = format!(
        "<STATION_CALLSIGN:5>K7TST<CALL:{}>{call}<QSO_DATE:8>20261201<TIME_ON:6>144122<BAND:3>20M<MODE:2>CW<{FIELD}:{}>{uuid}<COMMENT:{}>{comment}<EOR>",
        call.len(), uuid.len(), comment.len()
    );
    let rows = parse_adi_qsos(adif.as_bytes()).await?;
    Ok(engine.import_adif_qsos(rows, None, refresh).await?)
}

#[tokio::test]
async fn replay_safe_in_memory_and_sqlite() -> TestResult {
    for storage in [
        Arc::new(MemoryStorage::new()) as Arc<dyn EngineStorage>,
        Arc::new(SqliteStorageBuilder::new().in_memory().build()?),
    ] {
        let engine = LogbookEngine::new(Arc::clone(&storage));
        let first = import(&engine, "W1AW", UUID, "initial", false).await?;
        let original = first.affected_qsos.first().ok_or("missing initial QSO")?;
        let id = &original.local_id;
        let exported = String::from_utf8(serialize_adi_qsos(&first.affected_qsos, false))?;
        assert!(exported.contains(&format!("<{FIELD}:36>{UUID}")));
        assert!(!exported.contains("APP_QSORIPPER_IMPORT_FINGERPRINT"));

        let replay = import(&engine, "W1AW", &UUID.to_ascii_lowercase(), "initial", true).await?;
        assert_eq!(replay.records_skipped, 1);
        assert_eq!(
            storage.logbook().get_qso(id).await?.as_ref(),
            Some(original)
        );
        let mut local = original.clone();
        local.notes = Some("operator".into());
        local.extra_fields.clear();
        engine.update_qso(local).await?;
        let resend = import(&engine, "W1AW", UUID, "correction", true).await?;
        assert_eq!(resend.records_updated, 1);
        let updated = resend.affected_qsos.first().ok_or("missing refresh")?;
        assert_eq!(&updated.local_id, id);
        assert_eq!(updated.created_at, original.created_at);
        assert_eq!(updated.notes.as_deref(), Some("operator"));
        assert_eq!(updated.comment.as_deref(), Some("correction"));

        let conflict = import(&engine, "DX1BAD", UUID, "discard", true).await?;
        assert_eq!(conflict.records_skipped, 1);
        assert!(conflict
            .warnings
            .iter()
            .any(|w| w.contains("identity conflict")));
        assert!(!conflict.warnings.iter().any(|w| w.contains(UUID)));
        assert_eq!(storage.logbook().get_qso(id).await?.as_ref(), Some(updated));

        let mut duplicate = updated.clone();
        duplicate.local_id = "other-id".into();
        assert!(storage.logbook().insert_qso(&duplicate).await.is_err());
        let mut corrected = updated.clone();
        corrected.worked_callsign = "W2AW".into();
        corrected.extra_fields.clear();
        let corrected = engine.update_qso(corrected).await?;
        assert_eq!(
            corrected.extra_fields.get(FIELD).map(String::as_str),
            Some(UUID)
        );
        let local_replay = import(&engine, "W1AW", UUID, "replayed", true).await?;
        assert_eq!(local_replay.records_skipped, 1);
        assert_eq!(storage.logbook().get_qso(id).await?, Some(corrected));
        engine.delete_qso(id, false).await?;
        let deleted = import(&engine, "W1AW", UUID, "discard", true).await?;
        assert_eq!(deleted.records_skipped, 1);
        assert!(storage
            .logbook()
            .get_qso(id)
            .await?
            .is_some_and(|q| q.deleted_at.is_some()));
        assert_eq!(engine.restore_qso(id).await?.local_id, *id);
        engine.delete_qso(id, false).await?;
        assert_eq!(
            engine
                .purge_deleted_qsos(std::slice::from_ref(id), None)
                .await?,
            1
        );
        assert_eq!(
            import(&engine, "W1AW", UUID, "new", false)
                .await?
                .records_imported,
            1
        );
    }
    Ok(())
}

#[tokio::test]
async fn legacy_duplicates_are_preserved_and_block_automatic_merge() -> TestResult {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("legacy.db");
    let conn = sqlite::Connection::open(&path)?;
    conn.execute(include_str!("../src/migrations/0001_initial.sql"))?;
    for id in ["legacy1", "legacy2"] {
        let mut legacy = QsoRecord {
            local_id: id.into(),
            ..QsoRecord::default()
        };
        legacy.extra_fields.insert(FIELD.into(), UUID.into());
        let mut insert = conn.prepare("INSERT INTO qsos (local_id, station_callsign, worked_callsign, band, mode, sync_status, record) VALUES (?, 'K7TST','W1AW',0,0,0,?)")?;
        insert.bind((1, id))?;
        insert.bind((
            2,
            sqlite::Value::Binary(prost::Message::encode_to_vec(&legacy)),
        ))?;
        insert.next()?;
    }
    drop(conn);
    let storage = Arc::new(SqliteStorageBuilder::new().path(path).build()?);
    let engine = LogbookEngine::new(storage.clone());
    let result = import(&engine, "W1AW", UUID, "collision", true).await?;
    assert!(result
        .warnings
        .iter()
        .any(|w| w.contains("identity conflict")));
    let row = storage
        .logbook()
        .get_qso("legacy1")
        .await?
        .ok_or("legacy1")?;
    let key = ImportKey::external(&row).ok_or("key")?;
    assert_eq!(storage.logbook().find_import_key(&key).await?.len(), 2);
    assert!(storage.logbook().delete_qso("legacy2").await?);
    assert_eq!(storage.logbook().find_import_key(&key).await?, vec![row]);
    Ok(())
}

#[test]
fn only_registered_and_valid_producer_uuids_become_keys() {
    let mut qso = QsoRecord::default();
    qso.extra_fields
        .insert("APP_OTHER_UUID".into(), UUID.into());
    assert!(ImportKey::external(&qso).is_none());
    for raw in [
        "",
        "x",
        "00000000-0000-0000-0000-000000000000",
        "fffffffffffffffffffffffffffffffff",
        "not-valid-0000-0000-0000000000000000",
    ] {
        qso.extra_fields.insert(FIELD.into(), raw.into());
        assert!(ImportKey::external(&qso).is_none());
    }
    qso.extra_fields.insert(FIELD.into(), UUID.replace('-', ""));
    let compact = ImportKey::external(&qso);
    qso.extra_fields.insert(FIELD.into(), UUID.into());
    assert!(compact.is_some());
    assert_eq!(ImportKey::external(&qso), compact);
}

#[tokio::test]
async fn replay_after_sqlite_restart() -> TestResult {
    let temp = tempfile::tempdir()?;
    let builder = SqliteStorageBuilder::new().path(temp.path().join("replay.db"));
    let engine = LogbookEngine::new(Arc::new(builder.clone().build()?));
    let first = import(&engine, "W1AW", UUID, "initial", false).await?;
    assert_eq!(first.records_imported, 1);
    drop(engine);
    let reopened = LogbookEngine::new(Arc::new(builder.build()?));
    assert_eq!(
        import(&reopened, "W1AW", UUID, "initial", false)
            .await?
            .records_skipped,
        1
    );
    assert_eq!(
        import(&reopened, "DX1BAD", UUID, "discard", true)
            .await?
            .records_skipped,
        1
    );
    Ok(())
}
