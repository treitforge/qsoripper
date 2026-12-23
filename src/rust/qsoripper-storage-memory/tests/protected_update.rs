//! Protected update regression tests with isolated memory storage.
use prost_types::Timestamp;
use qsoripper_core::application::logbook::{LogbookEngine, LogbookError};
use qsoripper_core::domain::qso::QsoRecordBuilder;
use qsoripper_core::proto::qsoripper::domain::{Band, Mode};
use qsoripper_core::storage::EngineStorage;
use qsoripper_storage_memory::MemoryStorage;
use std::sync::Arc;

#[tokio::test]
async fn stale_nonoverlapping_edits_merge_and_same_field_conflicts(
) -> Result<(), Box<dyn std::error::Error>> {
    let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
    let engine = LogbookEngine::new(storage);
    let base = engine
        .log_qso(
            QsoRecordBuilder::new("K7TST", "K1ABC")
                .band(Band::Band20m)
                .mode(Mode::Cw)
                .timestamp(Timestamp {
                    seconds: 1_700_000_000,
                    nanos: 123,
                })
                .build(),
        )
        .await?;
    let mut first = base.clone();
    first.worked_grid = Some("FN31".into());
    engine.merge_qso_update(base.clone(), first).await?;
    let mut second = base.clone();
    second.comment = Some("operator note".into());
    let merged = engine.merge_qso_update(base.clone(), second).await?;
    assert_eq!(merged.worked_grid.as_deref(), Some("FN31"));
    assert_eq!(merged.comment.as_deref(), Some("operator note"));
    let mut conflicting = base.clone();
    conflicting.worked_grid = Some("CN87".into());
    assert!(matches!(
        engine.merge_qso_update(base, conflicting).await,
        Err(LogbookError::EditConflict { .. })
    ));
    assert_eq!(
        engine
            .logbook_store()
            .get_qso(&merged.local_id)
            .await?
            .and_then(|q| q.worked_grid),
        Some("FN31".into())
    );
    Ok(())
}

#[tokio::test]
async fn concurrent_disjoint_updates_both_commit() -> Result<(), Box<dyn std::error::Error>> {
    let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
    let engine = LogbookEngine::new(storage);
    let base = engine
        .log_qso(
            QsoRecordBuilder::new("K7TST", "K1ABC")
                .band(Band::Band20m)
                .mode(Mode::Cw)
                .timestamp(Timestamp {
                    seconds: 1_700_000_000,
                    nanos: 0,
                })
                .build(),
        )
        .await?;
    let mut first = base.clone();
    first.comment = Some("first".into());
    let mut second = base.clone();
    second.notes = Some("second".into());
    let (a, b) = tokio::join!(
        engine.merge_qso_update(base.clone(), first),
        engine.merge_qso_update(base.clone(), second)
    );
    a?;
    b?;
    let stored = engine
        .logbook_store()
        .get_qso(&base.local_id)
        .await?
        .ok_or("missing QSO")?;
    assert_eq!(stored.comment.as_deref(), Some("first"));
    assert_eq!(stored.notes.as_deref(), Some("second"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compare_and_swap_accepts_only_one_competing_writer(
) -> Result<(), Box<dyn std::error::Error>> {
    let storage = Arc::new(MemoryStorage::new());
    let engine = LogbookEngine::new(storage.clone());
    let base = engine
        .log_qso(
            QsoRecordBuilder::new("K7TST", "K1ABC")
                .band(Band::Band20m)
                .mode(Mode::Cw)
                .timestamp(Timestamp {
                    seconds: 1_700_000_000,
                    nanos: 0,
                })
                .build(),
        )
        .await?;
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let first_store = storage.clone();
    let second_store = storage.clone();
    let first_base = base.clone();
    let second_base = base;
    let first_barrier = barrier.clone();
    let first = tokio::spawn(async move {
        let mut replacement = first_base.clone();
        replacement.comment = Some("first".into());
        first_barrier.wait().await;
        first_store
            .logbook()
            .update_qso_if_unchanged(&first_base, &replacement)
            .await
    });
    let second = tokio::spawn(async move {
        let mut replacement = second_base.clone();
        replacement.comment = Some("second".into());
        barrier.wait().await;
        second_store
            .logbook()
            .update_qso_if_unchanged(&second_base, &replacement)
            .await
    });
    let a = first.await??;
    let b = second.await??;
    assert_ne!(a, b);
    Ok(())
}

#[tokio::test]
async fn stale_resolution_returns_the_new_current_record_without_writing(
) -> Result<(), Box<dyn std::error::Error>> {
    use qsoripper_core::proto::qsoripper::services::{QsoMergeChoice, QsoMergeResolution};
    let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
    let engine = LogbookEngine::new(storage);
    let base = engine
        .log_qso(
            QsoRecordBuilder::new("K7TST", "K1ABC")
                .band(Band::Band20m)
                .mode(Mode::Cw)
                .timestamp(Timestamp {
                    seconds: 1_700_000_000,
                    nanos: 0,
                })
                .build(),
        )
        .await?;
    let mut first = base.clone();
    first.comment = Some("first".into());
    let first_stored = engine.merge_qso_update(base.clone(), first).await?;
    let mut draft = base.clone();
    draft.comment = Some("draft".into());
    let conflict = engine.merge_qso_update(base.clone(), draft.clone()).await;
    let (shown, groups) = match conflict {
        Err(LogbookError::EditConflict { current, groups }) => (*current, groups),
        _ => return Err("expected conflict".into()),
    };
    let mut newer = first_stored.clone();
    newer.notes = Some("newer".into());
    engine.merge_qso_update(first_stored, newer).await?;
    let choices = groups
        .into_iter()
        .map(|group| QsoMergeResolution {
            group: Some(group),
            choice: QsoMergeChoice::Draft as i32,
        })
        .collect::<Vec<_>>();
    let stale = engine
        .merge_qso_update_resolved(base, draft, Some(shown), &choices)
        .await;
    match stale {
        Err(LogbookError::EditConflict { current, .. }) => {
            assert_eq!(current.comment.as_deref(), Some("first"));
            assert_eq!(current.notes.as_deref(), Some("newer"));
        }
        _ => return Err("expected updated conflict snapshot".into()),
    }
    Ok(())
}

#[tokio::test]
async fn unchanged_legacy_nan_survives_merge_and_resolution(
) -> Result<(), Box<dyn std::error::Error>> {
    use qsoripper_core::proto::qsoripper::domain::StationSnapshot;
    use qsoripper_core::proto::qsoripper::services::{QsoMergeChoice, QsoMergeResolution};
    let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
    let engine = LogbookEngine::new(storage.clone());
    let mut legacy = QsoRecordBuilder::new("K7TST", "K1ABC")
        .band(Band::Band20m)
        .mode(Mode::Cw)
        .timestamp(Timestamp {
            seconds: 1_700_000_000,
            nanos: 0,
        })
        .build();
    legacy.worked_latitude = Some(f64::NAN);
    legacy.station_snapshot = Some(StationSnapshot {
        latitude: Some(f64::NAN),
        ..Default::default()
    });
    storage.logbook().insert_qso(&legacy).await?;
    let mut first = legacy.clone();
    first.comment = Some("first".into());
    let current = engine.merge_qso_update(legacy.clone(), first).await?;
    let mut draft = legacy.clone();
    draft.comment = Some("draft".into());
    let groups = match engine.merge_qso_update(legacy.clone(), draft.clone()).await {
        Err(LogbookError::EditConflict {
            current: conflict_current,
            groups,
        }) => {
            assert!(conflict_current.worked_latitude.is_some_and(f64::is_nan));
            groups
        }
        _ => return Err("expected conflict".into()),
    };
    let choices = groups
        .into_iter()
        .map(|group| QsoMergeResolution {
            group: Some(group),
            choice: QsoMergeChoice::Draft as i32,
        })
        .collect::<Vec<_>>();
    let result = engine
        .merge_qso_update_resolved(legacy, draft, Some(current), &choices)
        .await?;
    assert_eq!(result.comment.as_deref(), Some("draft"));
    assert!(result.worked_latitude.is_some_and(f64::is_nan));
    assert!(result
        .station_snapshot
        .and_then(|s| s.latitude)
        .is_some_and(f64::is_nan));
    Ok(())
}

#[tokio::test]
async fn reject_new_or_changed_nonfinite_worked_coordinates(
) -> Result<(), Box<dyn std::error::Error>> {
    let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
    let engine = LogbookEngine::new(storage);
    let base = engine
        .log_qso(
            QsoRecordBuilder::new("K7TST", "K1ABC")
                .band(Band::Band20m)
                .mode(Mode::Cw)
                .timestamp(Timestamp {
                    seconds: 1_700_000_000,
                    nanos: 0,
                })
                .build(),
        )
        .await?;
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut draft = base.clone();
        draft.worked_latitude = Some(value);
        assert!(matches!(
            engine.merge_qso_update(base.clone(), draft).await,
            Err(LogbookError::Validation(_))
        ));
    }
    Ok(())
}

#[tokio::test]
async fn nonfinite_worked_coordinates_fail_public_create_and_changed_legacy_update(
) -> Result<(), Box<dyn std::error::Error>> {
    use qsoripper_core::proto::qsoripper::domain::StationProfile;
    let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
    let engine = LogbookEngine::new(storage.clone());
    let profile = StationProfile {
        station_callsign: "K7TST".into(),
        ..Default::default()
    };
    let mut draft = QsoRecordBuilder::new("K7TST", "K1ABC")
        .band(Band::Band20m)
        .mode(Mode::Cw)
        .timestamp(Timestamp {
            seconds: 1_700_000_000,
            nanos: 0,
        })
        .build();
    draft.worked_longitude = Some(f64::INFINITY);
    assert!(matches!(
        engine
            .log_qso_with_station_profile(draft.clone(), Some(&profile))
            .await,
        Err(LogbookError::Validation(_))
    ));
    // A historical imported nonfinite value must not block an unrelated edit.
    storage.logbook().insert_qso(&draft).await?;
    let mut unrelated = draft.clone();
    unrelated.comment = Some("unrelated".into());
    engine.update_qso(unrelated).await?;
    let mut changed = draft.clone();
    changed.worked_longitude = Some(f64::NEG_INFINITY);
    assert!(matches!(
        engine.update_qso(changed).await,
        Err(LogbookError::Validation(_))
    ));
    let mut cleared = draft;
    cleared.worked_longitude = None;
    engine.update_qso(cleared).await?;
    Ok(())
}
