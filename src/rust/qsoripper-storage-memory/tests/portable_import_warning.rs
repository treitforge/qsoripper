//! Import warning coverage with isolated memory storage.

#![allow(clippy::indexing_slicing)]

use std::sync::Arc;

use prost_types::Timestamp;
use qsoripper_core::application::logbook::LogbookEngine;
use qsoripper_core::domain::qso::QsoRecordBuilder;
use qsoripper_core::proto::qsoripper::domain::{Band, Mode};
use qsoripper_core::storage::EngineStorage;
use qsoripper_storage_memory::MemoryStorage;

#[tokio::test]
async fn import_warns_once_for_accepted_portable_grids() -> Result<(), Box<dyn std::error::Error>> {
    let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
    let engine = LogbookEngine::new(storage);
    let mut portable = QsoRecordBuilder::new("K7TST", "W1AW/8")
        .band(Band::Band20m)
        .mode(Mode::Cw)
        .timestamp(Timestamp {
            seconds: 1_700_000_000,
            nanos: 0,
        })
        .build();
    portable.worked_grid = Some("FN31".into());
    let first = engine
        .import_adif_qsos(vec![portable.clone(), portable.clone()], None, false)
        .await?;
    assert_eq!(first.records_imported, 1);
    assert_eq!(first.records_skipped, 1);
    assert_eq!(first.affected_qsos[0].worked_grid.as_deref(), Some("FN31"));
    assert!(first.affected_qsos[0].worked_grid_unverified);
    let mut edited = first.affected_qsos[0].clone();
    edited.comment = Some("manual note".into());
    edited.worked_grid_unverified = false; // Legacy clients do not send the marker.
    let edited = engine.update_qso(edited).await?;
    assert!(edited.worked_grid_unverified);
    let mut changed = edited;
    changed.worked_grid = Some("EN80".into());
    let changed = engine.update_qso(changed).await?;
    assert!(!changed.worked_grid_unverified);
    assert!(first
        .warnings
        .iter()
        .any(|w| w
            == "Imported or refreshed QSOs with slash callsigns and unverified grid sources: 1."));
    let skipped = engine
        .import_adif_qsos(vec![portable.clone()], None, false)
        .await?;
    assert!(!skipped
        .warnings
        .iter()
        .any(|w| w.contains("unverified grid sources")));
    portable.comment = Some("updated".into());
    let refreshed = engine.import_adif_qsos(vec![portable], None, true).await?;
    assert_eq!(refreshed.records_updated, 1);
    assert_eq!(
        refreshed.affected_qsos[0].worked_grid.as_deref(),
        Some("FN31")
    );
    assert!(refreshed.affected_qsos[0].worked_grid_unverified);
    let base = refreshed.affected_qsos[0].clone();
    let mut edited = base.clone();
    edited.comment = Some("protected edit".into());
    edited.worked_grid_unverified = false;
    let edited = engine.merge_qso_update(base, edited).await?;
    assert!(edited.worked_grid_unverified);
    let mut changed = edited.clone();
    changed.worked_grid = Some("EN80".into());
    assert!(
        !engine
            .merge_qso_update(edited, changed)
            .await?
            .worked_grid_unverified
    );
    assert!(refreshed
        .warnings
        .iter()
        .any(|w| w
            == "Imported or refreshed QSOs with slash callsigns and unverified grid sources: 1."));
    Ok(())
}
