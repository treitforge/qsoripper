use super::{local, refs::Sites, worked};
use crate::{form::LogForm, grpc};
use qsoripper_core::proto::qsoripper::domain::{
    ActivityLocation, ActivityProgram, StationSnapshot,
};

#[test]
fn duplicate_parks_keep_the_first_site_and_preserve_both_programs() {
    let mut form = LogForm::new();
    form.callsign = "W1TUI".into();
    form.worked_sites = "us-0015,us-10000 US-0015, w7o/cc-001".into();
    form.local_sites = "us-0002@us-wa,us-0001 W7O/CC-002".into();
    let record = grpc::build_new_qso(&form, Some((Some("FN31".into()), None, None, None))).unwrap();
    assert_eq!(worked(&record), "US-0015,US-10000,W7O/CC-001");
    assert_eq!(local(&record), "US-0002@US-WA,US-0001,W7O/CC-002");
    assert!(record.worked_grid.is_none());
    assert!(record.activation_session_id.is_none());
    form.worked_grid = "CN87".into();
    assert_eq!(
        grpc::build_new_qso(&form, None)
            .unwrap()
            .worked_grid
            .as_deref(),
        Some("CN87")
    );
}

#[test]
fn exact_references_validate_before_any_catalog_request() {
    for text in [
        "bad",
        ",US-0001",
        "US-0001,",
        "W7O/CC-001,W7O/CC-002",
        "US-010",
    ] {
        assert!(Sites::parse(text).is_err(), "{text}");
    }
    let parks = (0..33)
        .map(|n| format!("US-{n:04}"))
        .collect::<Vec<_>>()
        .join(",");
    assert!(Sites::parse(&parks)
        .unwrap()
        .for_visit(ActivityProgram::Pota)
        .is_err());
    assert!(Sites::parse("US-1000")
        .unwrap()
        .for_visit(ActivityProgram::Sota)
        .is_err());
    let sites = || Sites::parse("US-0001,W7O/CC-001,US-0002").unwrap();
    assert_eq!(
        Sites::select_summit("US-0001,W7O/CC-001", "W7O/CC-002"),
        "W7O/CC-002,US-0001"
    );
    assert_eq!(
        sites().for_visit(ActivityProgram::Sota).unwrap(),
        ["W7O/CC-001", "US-0001", "US-0002"]
    );
    assert_eq!(
        sites().for_visit(ActivityProgram::Pota).unwrap(),
        ["US-0001", "US-0002", "W7O/CC-001"]
    );
    assert!(Sites::parse("W7O/CC-001")
        .unwrap()
        .for_visit(ActivityProgram::Pota)
        .is_err());
    assert!(Sites::parse("")
        .unwrap()
        .for_visit(ActivityProgram::Pota)
        .is_err());
    assert_eq!(
        Sites::append("W7O/CC-001", "US-0001").unwrap(),
        "US-0001,W7O/CC-001"
    );
    assert!(Sites::append("W7O/CC-001", "W7O/CC-002").is_err());
}

#[test]
fn clearing_references_and_editing_the_operator_keeps_the_original_location() {
    let mut initial = LogForm::new();
    initial.callsign = "W1TUI".into();
    initial.station_callsign = "K7TST".into();
    initial.snapshot_station_callsign = "K7TST".into();
    initial.worked_sites = "US-0001,W7O/CC-001".into();
    let mut row = grpc::build_new_qso(&initial, None).unwrap();
    let site = ActivityLocation {
        reference: "US-0010".into(),
        ..ActivityLocation::default()
    };
    row.station_snapshot = Some(StationSnapshot {
        station_callsign: "K7TST".into(),
        activity_location: Some(Box::new(site.clone())),
        altitude_meters: Some(350.0),
        gridsquare_ext: Some("LL".into()),
        ..StationSnapshot::default()
    });
    let mut edits = initial.clone();
    edits.worked_sites.clear();
    edits.snapshot_operator_name = "New name".into();
    let updated = grpc::build_recovered_qso(&edits, &row, &initial).unwrap();
    assert!(worked(&updated).is_empty());
    let snapshot = updated.station_snapshot.unwrap();
    assert_eq!(snapshot.activity_location.as_deref(), Some(&site));
    assert_eq!(snapshot.altitude_meters, Some(350.0));
    assert_eq!(snapshot.gridsquare_ext.as_deref(), Some("LL"));
    assert_eq!(snapshot.operator_name.as_deref(), Some("New name"));
}
