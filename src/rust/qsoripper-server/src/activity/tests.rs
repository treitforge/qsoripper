mod activation;

use super::*;
use crate::runtime_config::{
    STATION_CALLSIGN_ENV_VAR, STATION_COUNTY_ENV_VAR, STATION_GRID_ENV_VAR,
};
use qsoripper_core::proto::qsoripper::domain::{
    ActivityProgram::{Pota, Sota},
    Band, GeoPoint, Mode, QsoRecord, StationProfile,
};
use std::{collections::BTreeMap, fs};
use time::{Duration, OffsetDateTime};
use tonic::Code;

type TestResult = Result<(), Box<dyn std::error::Error>>;
const PARKS: &[u8] = include_bytes!("../../../../../tests/fixtures/activity_pota.csv");
const SUMMITS: &[u8] = include_bytes!("../../../../../tests/fixtures/activity_sota.csv");

fn service(dir: &Path, home: bool) -> Result<CatalogService, String> {
    let config = if home {
        BTreeMap::from([
            (STATION_CALLSIGN_ENV_VAR.into(), "K7TST".into()),
            (STATION_GRID_ENV_VAR.into(), "CN87".into()),
            (STATION_COUNTY_ENV_VAR.into(), "King".into()),
        ])
    } else {
        BTreeMap::new()
    };
    let runtime = Arc::new(RuntimeConfigManager::new(config)?);
    let setup = Arc::new(SetupState::load(dir.join("config.toml"))?);
    Ok(CatalogService {
        runtime,
        setup,
        parks: Arc::new(Cache::new(Pota, dir, Some(dir.join("parks.csv")))),
        summits: Arc::new(Cache::new(Sota, dir, Some(dir.join("summits.csv")))),
        queries: Arc::new(Semaphore::new(1)),
    })
}

fn select(program: ActivityProgram, reference: &str) -> Request<SelectActivityLocationRequest> {
    Request::new(SelectActivityLocationRequest {
        program: program.into(),
        reference: reference.into(),
    })
}

fn draft() -> QsoRecord {
    QsoRecord {
        utc_timestamp: Some(qsoripper_core::utc::to_timestamp(OffsetDateTime::now_utc())),
        worked_callsign: "W1AW/P".into(),
        band: Band::Band20m.into(),
        mode: Mode::Cw.into(),
        ..Default::default()
    }
}

#[test]
fn provider_rows_retain_quoted_names_and_valid_locations() -> TestResult {
    let now = OffsetDateTime::now_utc();
    let parks = search::Index::new(provider::parse(Pota, "POTA CSV".into(), PARKS, now)?);
    assert_eq!(parks.snapshot.locations.len(), 5);
    let matches = parks.search("CAFÉ", 20);
    let site = matches.first().ok_or("missing park")?;
    assert_eq!(site.display_name, "Café, \"The Pines\"");
    assert_eq!(site.grid, "FN54VH");
    assert_eq!(site.source, "POTA CSV");
    assert_eq!(site.source_version.len(), 64);
    assert!(parks
        .lookup("XX-1235")
        .ok_or("missing park")?
        .coordinates
        .is_none());
    assert!(parks.lookup("XX-1236").is_none());
    assert!(parks.lookup("US-0015@US-MD").is_some());
    assert!(parks.lookup("US-0015@US-NY").is_none());
    assert_eq!(parks.search("US-00", 2).len(), 2);
    let summits = search::Index::new(provider::parse(Sota, "SOTA CSV".into(), SUMMITS, now)?);
    assert_eq!(summits.snapshot.locations.len(), 3);
    let peak = summits.lookup("W7O/CC-001").ok_or("missing summit")?;
    assert_eq!(peak.association, "USA - Oregon");
    assert_eq!(peak.grid, "CN84FM");
    assert_eq!(peak.altitude_meters, Some(1249.0));
    assert_eq!(summits.search("W7O/CC-001", 1), [peak]);
    let origin = search::station_origin(&StationProfile {
        grid: Some("CN84".into()),
        ..Default::default()
    })
    .ok_or("grid origin")?;
    assert_eq!(summits.nearby(&origin, 150.0, 2).len(), 2);
    Ok(())
}

#[test]
fn rejects_unbounded_or_unusable_feeds() {
    let now = OffsetDateTime::now_utc();
    for invalid in [
        &b"bad,header\n1,2"[..],
        &[0xff],
        b"reference,name\n\"broken",
        &vec![b'A'; 4097],
        b"\0",
        SUMMITS,
    ] {
        assert!(provider::parse(Pota, String::new(), invalid, now).is_err());
    }
    assert!(provider::parse(Sota, String::new(), PARKS, now).is_err());
}

#[tokio::test]
async fn last_good_cache_survives_bad_refresh_replacement_and_restart() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("pota-v1.pb");
    let old = OffsetDateTime::now_utc() - Duration::days(8);
    let snapshot = provider::parse(Pota, "POTA CSV".into(), PARKS, old)?;
    cache::persist(&path, &snapshot)?;
    let engine = service(dir.path(), true)?;
    let initial = engine.parks.status().await;
    assert!(initial.stale && initial.last_error.is_none());
    let offline = engine.parks.refresh().await;
    assert!(offline.last_error.is_some());
    assert_eq!(initial.last_success, offline.last_success);
    assert!(engine.lookup(Pota, "us-0001").await?.is_some());
    let input = dir.path().join("parks.csv");
    fs::write(&input, b"wrong format")?;
    let bad = engine.parks.refresh().await;
    assert_eq!(bad.last_error.as_deref(), Some(provider::INVALID));
    assert_eq!(bad.location_count, 5);
    assert_eq!(service(dir.path(), false)?.parks.status().await, initial);

    fs::write(&path, b"corrupt data")?;
    let cold = service(dir.path(), false)?;
    assert!(cold.parks.status().await.last_error.is_some());
    assert!(cold.parks.index().await.is_none());
    fs::write(&input, PARKS)?;
    let fresh = cold.parks.refresh().await;
    assert!(!fresh.stale && fresh.last_error.is_none());
    assert_eq!(fresh.location_count, 5);
    assert_eq!(service(dir.path(), false)?.parks.status().await, fresh);
    let mut bytes = fs::read(&path)?;
    *bytes.last_mut().ok_or("empty cache")? ^= 1;
    fs::write(&path, bytes)?;
    assert!(service(dir.path(), false)?
        .parks
        .status()
        .await
        .last_error
        .is_some());
    Ok(())
}

#[tokio::test]
async fn service_uses_local_origin_and_preserves_qso_history() -> TestResult {
    let dir = tempfile::tempdir()?;
    let engine = service(dir.path(), true)?;
    let base = engine.runtime.effective_station_profile().await;
    fs::write(dir.path().join("parks.csv"), PARKS)?;
    let refresh = Request::new(RefreshActivityCatalogRequest {
        program: Pota.into(),
    });
    assert_eq!(
        engine
            .refresh_activity_catalog(refresh)
            .await?
            .into_inner()
            .status
            .ok_or("status")?
            .location_count,
        5
    );
    let context = engine
        .select_activity_location(select(Pota, " us-0001 "))
        .await?
        .into_inner()
        .context
        .ok_or("context")?;
    let site = context.activity_location.ok_or("selected park")?;
    assert_eq!(site.reference, "US-0001");
    let profile = context
        .effective_active_profile
        .ok_or("effective profile")?;
    assert_eq!(profile.grid.as_deref(), Some("FN54VH"));
    assert!(profile.county.is_none());
    let nearby = engine
        .nearby_activities(Request::new(NearbyActivitiesRequest {
            program: Pota.into(),
            radius_km: Some(2.0),
            ..Default::default()
        }))
        .await?
        .into_inner()
        .results;
    assert_eq!(nearby.len(), 2);
    assert!(nearby.first().ok_or("nearest")?.bearing_degrees.is_none());
    let second = nearby.last().ok_or("next")?;
    assert!((second.distance_km - 1.11195).abs() < 0.00001);
    assert_eq!(second.bearing_degrees, Some(0.0));

    let (log, effective) = engine.runtime.create_context().await?;
    let saved = log
        .log_qso_with_station_profile(draft(), effective.as_ref())
        .await?;
    assert_eq!(saved.my_pota_refs, ["US-0001"]);
    assert_eq!(
        saved
            .station_snapshot
            .as_ref()
            .and_then(|s| s.activity_location.as_deref()),
        Some(&site)
    );
    assert!(saved.worked_grid.is_none());
    assert_eq!(engine.runtime.logbook_context().await.1, base);
    engine
        .clear_activity_location(Request::new(ClearActivityLocationRequest {}))
        .await?;
    assert_eq!(engine.runtime.effective_station_profile().await, base);
    assert_eq!(log.get_qso(&saved.local_id).await?, saved);

    fs::write(dir.path().join("summits.csv"), SUMMITS)?;
    engine.summits.refresh().await;
    engine
        .select_activity_location(select(Sota, "W7O/CC-001"))
        .await?;
    let (log, effective) = engine.runtime.create_context().await?;
    let summit = log
        .log_qso_with_station_profile(draft(), effective.as_ref())
        .await?;
    assert_eq!(summit.my_sota_ref.as_deref(), Some("W7O/CC-001"));
    assert_eq!(
        summit.station_snapshot.and_then(|s| s.altitude_meters),
        Some(1249.0)
    );
    engine
        .runtime
        .set_session_station_profile_override(Some(StationProfile {
            station_callsign: "N7TEST".into(),
            ..Default::default()
        }))
        .await?;
    assert!(engine.runtime.station_context().await.1.is_none());
    Ok(())
}

#[tokio::test]
async fn validates_queries_and_handles_missing_context_without_logbook_io() -> TestResult {
    let dir = tempfile::tempdir()?;
    let engine = service(dir.path(), false)?;
    assert!(limit(101).is_err());
    assert!(engine.lookup(Pota, "not-a-ref").await.is_err());
    assert!(engine.lookup(Sota, "W7O/CC-001").await?.is_none());
    assert!(engine.cache(ActivityProgram::Unspecified).is_err());
    for query in [String::new(), "a".repeat(129), "a\nb".into()] {
        assert!(engine
            .search_activities(Request::new(SearchActivitiesRequest {
                program: Pota.into(),
                query,
                limit: 1
            }))
            .await
            .is_err());
    }
    for radius in [0.0, -1.0, 1001.0, f64::NAN] {
        assert!(engine
            .nearby_activities(Request::new(NearbyActivitiesRequest {
                program: Pota.into(),
                radius_km: Some(radius),
                ..Default::default()
            }))
            .await
            .is_err());
    }
    let invalid = GeoPoint {
        latitude: f64::INFINITY,
        longitude: 0.0,
    };
    assert!(engine
        .nearby_activities(Request::new(NearbyActivitiesRequest {
            program: Pota.into(),
            origin: Some(invalid),
            ..Default::default()
        }))
        .await
        .is_err());
    fs::write(dir.path().join("parks.csv"), PARKS)?;
    engine.parks.refresh().await;
    for (reference, code) in [
        ("XX-1235", Code::FailedPrecondition),
        ("US-0001", Code::FailedPrecondition),
        ("US-9999", Code::NotFound),
    ] {
        let error = engine
            .select_activity_location(select(Pota, reference))
            .await
            .err()
            .ok_or("unexpected success")?;
        assert_eq!(error.code(), code);
    }
    let search = engine
        .search_activities(Request::new(SearchActivitiesRequest {
            program: Pota.into(),
            query: "national".into(),
            limit: 0,
        }))
        .await?
        .into_inner();
    assert_eq!(search.locations.len(), 3);
    Ok(())
}
