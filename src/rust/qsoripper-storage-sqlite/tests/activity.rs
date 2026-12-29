//! Shared activity interchange fixtures and storage migration.

#![expect(
    clippy::indexing_slicing,
    reason = "fixture positions and required ADIF keys are assertions"
)]

use qsoripper_core::adif::{parse_adi_qsos, serialize_adi_qsos, AdifMapper};
use qsoripper_core::application::logbook::LogbookEngine;
use qsoripper_core::domain::activity::{valid_pota, valid_sota};
use qsoripper_core::proto::qsoripper::domain::QsoRecord;
use qsoripper_core::storage::EngineStorage;
use qsoripper_storage_memory::MemoryStorage;
use qsoripper_storage_sqlite::SqliteStorageBuilder;
use std::sync::Arc;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;
const ADI: &[u8] = include_bytes!("../../../../tests/fixtures/activity_references.adi");

fn check_fixture(rows: &[QsoRecord]) {
    assert_eq!(rows.len(), 4);
    let active = &rows[0];
    assert_eq!(active.my_pota_refs, ["US-0001"]);
    assert_eq!(active.my_sota_ref.as_deref(), Some("W7O/CC-001"));
    assert_eq!(active.extra_fields["MY_SIG_INFO"], "  Local = extra  ");
    assert!(active.pota_refs.is_empty());
    let hunter = &rows[1];
    assert_eq!(hunter.pota_refs, ["8P-0012"]);
    assert_eq!(hunter.sota_ref.as_deref(), Some("G/LD-003"));
    assert_eq!(hunter.extra_fields["SIG_INFO"], "  Other info  ");
    assert!(hunter.my_pota_refs.is_empty());
    let p2p = &rows[2];
    assert_eq!(p2p.my_pota_refs, ["VE-5082@CA-AB", "K-0059"]);
    assert_eq!(p2p.pota_refs, ["US-10000", "US-0009"]);
    assert_eq!(p2p.extra_fields["MY_SIG"], "Other");
    assert_eq!(p2p.extra_fields["SIG"], "SOTA");
    assert!(!p2p.extra_fields.contains_key("MY_POTA_REF"));
    assert!(!p2p.extra_fields.contains_key("POTA_REF"));
    assert!(p2p.contest_id.is_none());
    let malformed = &rows[3];
    assert!(malformed.my_pota_refs.is_empty() && malformed.pota_refs.is_empty());
    assert!(malformed.my_sota_ref.is_none() && malformed.sota_ref.is_none());
    assert_eq!(malformed.extra_fields["MY_POTA_REF"], "US-0001,,US-0002");
    assert_eq!(malformed.extra_fields["POTA_REF"], "  BAD, US-0001  ");
    assert_eq!(malformed.extra_fields["MY_SOTA_REF"], "W7O/CC-001,G/LD-003");
    assert_eq!(malformed.extra_fields["SOTA_REF"], "W1???");
    assert_eq!(malformed.extra_fields["SIG_INFO"], "  US-1234  ");
}

#[tokio::test]
async fn activity_round_trip_and_edit() -> Result {
    for storage in [
        Arc::new(MemoryStorage::new()) as Arc<dyn EngineStorage>,
        Arc::new(SqliteStorageBuilder::new().in_memory().build()?),
    ] {
        let engine = LogbookEngine::new(storage);
        let rows = parse_adi_qsos(ADI).await?;
        check_fixture(&rows);
        let mut saved = engine
            .import_adif_qsos(rows, None, false)
            .await?
            .affected_qsos;
        check_fixture(&saved);
        let id = saved[2].local_id.clone();
        let mut p2p = engine.get_qso(&id).await?;
        p2p.comment = Some("unchanged references".into());
        p2p.extra_fields.insert("pota_ref".into(), "K-9999".into());
        let fields = AdifMapper::qso_to_adif_fields(&p2p);
        assert_eq!(
            fields
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case("POTA_REF"))
                .count(),
            1
        );
        engine.update_qso(p2p).await?;
        saved[2] = engine.get_qso(&id).await?;
        assert!(!saved[2].extra_fields.contains_key("pota_ref"));
        let exported = serialize_adi_qsos(&saved, true);
        let parsed = parse_adi_qsos(&exported).await?;
        check_fixture(&parsed);
        assert!(engine
            .import_adif_qsos(parsed, None, false)
            .await?
            .affected_qsos
            .is_empty());
        let update = std::str::from_utf8(ADI)?
            .replace("US-10000,US-0009,US-10000", "US-0001,US-0002,US-0003  ")
            .replace("<MY_SOTA_REF:10>W7W/KG-001", "");
        let refreshed = engine
            .import_adif_qsos(parse_adi_qsos(update.as_bytes()).await?, None, true)
            .await?;
        assert_eq!(refreshed.records_updated, 1);
        let changed = engine.get_qso(&id).await?;
        assert_eq!(changed.pota_refs, ["US-0001", "US-0002", "US-0003"]);
        assert_eq!(changed.my_sota_ref.as_deref(), Some("W7W/KG-001"));
    }
    Ok(())
}

#[tokio::test]
async fn activity_legacy_blob_is_usable_after_restart() -> Result {
    let temp = tempfile::tempdir()?;
    let builder = SqliteStorageBuilder::new().path(temp.path().join("legacy.db"));
    let mut legacy = parse_adi_qsos(ADI).await?.remove(0);
    legacy.my_pota_refs.clear();
    legacy.my_sota_ref = None;
    legacy
        .extra_fields
        .insert("MY_POTA_REF".into(), "K-1234,us-0001".into());
    legacy
        .extra_fields
        .insert("SOTA_REF".into(), "G/LD-003".into());
    builder
        .clone()
        .build()?
        .logbook()
        .insert_qso(&legacy)
        .await?;
    let engine = LogbookEngine::new(Arc::new(builder.clone().build()?));
    let mut saved = engine.get_qso(&legacy.local_id).await?;
    assert_eq!(saved.my_pota_refs, ["K-1234", "US-0001"]);
    assert_eq!(saved.sota_ref.as_deref(), Some("G/LD-003"));
    assert!(!saved.extra_fields.contains_key("MY_POTA_REF"));
    saved.my_pota_refs.clear();
    engine.update_qso(saved).await?;
    drop(engine);
    let reopened = LogbookEngine::new(Arc::new(builder.build()?));
    assert!(reopened
        .get_qso(&legacy.local_id)
        .await?
        .my_pota_refs
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn activity_validates_dedicated_fields_on_create_and_update() -> Result {
    let engine = LogbookEngine::new(Arc::new(MemoryStorage::new()));
    let mut qso = parse_adi_qsos(ADI).await?.remove(1);
    qso.pota_refs = vec![" k-0059 ".into(), "K-0059".into(), "K-0059@US-CA".into()];
    let stored = engine.log_qso(qso).await?;
    assert_eq!(stored.pota_refs, ["K-0059", "K-0059@US-CA"]);
    for field in 0..4 {
        let mut invalid = stored.clone();
        match field {
            0 => invalid.my_pota_refs.push("K-1".into()),
            1 => invalid.pota_refs.push("K-0040,K-2222".into()),
            2 => invalid.my_sota_ref = Some(String::new()),
            _ => invalid.sota_ref = Some("G//LD-003".into()),
        }
        assert!(engine.update_qso(invalid).await.is_err());
    }
    assert_eq!(engine.get_qso(&stored.local_id).await?, stored);
    Ok(())
}

#[test]
fn activity_preserves_invalid_shadows_and_exports_each_tag_once() {
    let mut qso = QsoRecord {
        my_sota_ref: Some("G/LD-003".into()),
        my_pota_refs: vec!["US-4321".into()],
        extra_fields: std::collections::HashMap::from([
            ("pota_ref".into(), "US-0002".into()),
            ("POTA_REF".into(), "US-0001".into()),
            ("MY_POTA_REF".into(), " US-4321,, ".into()),
            ("MY_SOTA_REF".into(), "bad".into()),
            ("sota_ref".into(), "duplicate".into()),
            ("SOTA_REF".into(), "unknown".into()),
        ]),
        ..Default::default()
    };
    qsoripper_core::domain::activity::normalize(&mut qso);
    assert_eq!(qso.pota_refs, ["US-0001"]);
    assert_eq!(qso.extra_fields.len(), 4);
    assert_eq!(qso.extra_fields["MY_POTA_REF"], " US-4321,, ");
    assert_eq!(qso.extra_fields["MY_SOTA_REF"], "bad");
    let fields = AdifMapper::qso_to_adif_fields(&qso);
    for (tag, value) in [
        ("POTA_REF", "US-0001"),
        ("MY_POTA_REF", "US-4321"),
        ("MY_SOTA_REF", "G/LD-003"),
        ("SOTA_REF", "unknown"),
    ] {
        let matches: Vec<_> = fields
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(tag))
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(matches, [value]);
    }
}

#[test]
fn activity_uses_the_adif_reference_shapes() {
    assert!(valid_pota("8P-0012@CA-AB"));
    assert!(valid_pota("AB12-12345@GB-A12"));
    assert!(valid_sota("3B8/MU-001"));
    for bad in [
        "US-123",
        "P-0001@",
        "K-1000@US",
        "K-0234@1S-AB",
        "K-0059@US-A@A",
        "K-00000x",
        "ABCD5-0001",
        "K-1٢34",
    ] {
        assert!(!valid_pota(bad));
    }
    for bad in [
        "G/LD-0",
        "G/L D-001",
        "/LD-010",
        "G/-010",
        "G/LD001",
        "G/LD-0A1",
    ] {
        assert!(!valid_sota(bad));
    }
}
