use super::*;
use qsoripper_core::domain::qso::new_local_id;
use qsoripper_core::proto::qsoripper::domain::ActivationStatus;
use qsoripper_core::proto::qsoripper::services::{
    activation_service_server::ActivationService, ExportActivationAdifRequest,
    GetActivationRequest, GetActiveActivationRequest, ListActivationQsosRequest,
    ListActivationsRequest, ResumeActivationRequest, SetQsoActivationRequest,
    StartActivationRequest, StopActivationRequest,
};
use tokio_stream::StreamExt;

fn assert_failure<T>(response: Result<T, Status>, code: Code) {
    assert_eq!(response.err().map(|status| status.code()), Some(code));
}

fn start() -> StartActivationRequest {
    StartActivationRequest {
        operation_id: new_local_id(),
        program: Pota.into(),
        references: vec![" us-0001 ".into(), "US-0002".into(), "US-0001".into()],
        notes: "Portable test".into(),
    }
}

#[tokio::test]
async fn activation_validates_inputs_before_writing() -> TestResult {
    let dir = tempfile::tempdir()?;
    let engine = service(dir.path(), false)?;
    assert_failure(
        engine.start_activation(Request::new(start())).await,
        Code::FailedPrecondition,
    );
    let engine = service(dir.path(), true)?;
    for invalid in [
        StartActivationRequest {
            operation_id: String::new(),
            ..start()
        },
        StartActivationRequest {
            operation_id: "00000000-0000-0000-0000-000000000000".into(),
            ..start()
        },
        StartActivationRequest {
            program: 42,
            ..start()
        },
        StartActivationRequest {
            program: Sota.into(),
            ..start()
        },
        StartActivationRequest {
            notes: "é".repeat(2049),
            ..start()
        },
        StartActivationRequest {
            notes: "a\0b".into(),
            ..start()
        },
        StartActivationRequest {
            references: vec![],
            ..start()
        },
        StartActivationRequest {
            references: vec!["US-9999".into(); 33],
            ..start()
        },
        StartActivationRequest {
            references: vec!["W7O/CC-001".into()],
            ..start()
        },
        StartActivationRequest {
            references: vec!["US-0001".into(), "W7O/CC-001".into(), "W7O/CC-002".into()],
            ..start()
        },
        StartActivationRequest {
            references: vec!["ÚS-0001".into()],
            ..start()
        },
    ] {
        assert_failure(
            engine.start_activation(Request::new(invalid)).await,
            Code::InvalidArgument,
        );
    }
    for (limit, offset) in [(501, 0), (0, u32::MAX)] {
        assert_failure(
            engine
                .list_activations(Request::new(ListActivationsRequest { limit, offset }))
                .await,
            Code::InvalidArgument,
        );
    }
    assert!(engine
        .list_activations(Request::new(ListActivationsRequest::default()))
        .await?
        .into_inner()
        .sessions
        .is_empty());
    assert_failure(
        engine
            .get_activation(Request::new(GetActivationRequest {
                session_id: new_local_id(),
            }))
            .await,
        Code::NotFound,
    );
    assert_failure(
        engine
            .set_qso_activation(Request::new(SetQsoActivationRequest::default()))
            .await,
        Code::InvalidArgument,
    );
    Ok(())
}

#[tokio::test]
async fn activation_retries_and_new_contacts_keep_the_original_site() -> TestResult {
    let dir = tempfile::tempdir()?;
    let engine = service(dir.path(), true)?;
    let file = dir.path().join("parks.csv");
    fs::write(&file, PARKS)?;
    engine.parks.refresh().await;
    let request = start();
    let visit = engine
        .start_activation(Request::new(request.clone()))
        .await?
        .into_inner()
        .session
        .ok_or("missing session")?;
    assert_eq!(visit.references, ["US-0001", "US-0002"]);
    let station = visit.station_snapshot.as_ref().ok_or("station")?;
    assert_eq!(station.operator_callsign.as_deref(), Some("K7TST"));
    assert_eq!(station.grid.as_deref(), Some("FN54VH"));
    assert_eq!(
        station
            .activity_location
            .as_ref()
            .ok_or("site")?
            .display_name,
        "Acadia National Park"
    );
    fs::write(
        &file,
        std::str::from_utf8(PARKS)?.replace("Acadia National Park", "Renamed Park"),
    )?;
    engine.parks.refresh().await;
    assert_eq!(
        engine
            .lookup(Pota, "US-0001")
            .await?
            .ok_or("park")?
            .display_name,
        "Renamed Park"
    );
    assert_eq!(
        engine
            .start_activation(Request::new(request.clone()))
            .await?
            .into_inner()
            .session
            .as_ref(),
        Some(&visit)
    );
    let mut conflict = request.clone();
    conflict.notes.clear();
    for attempted in [conflict, start()] {
        assert_failure(
            engine.start_activation(Request::new(attempted)).await,
            Code::AlreadyExists,
        );
    }
    let (log, profile) = engine.runtime.create_context().await?;
    let mut qso = draft();
    qso.pota_refs.push("US-0015".into());
    let saved = log
        .log_qso_with_station_profile(qso, profile.as_ref())
        .await?;
    assert_eq!(
        saved.activation_session_id.as_ref(),
        Some(&visit.session_id)
    );
    assert_eq!(saved.station_snapshot, visit.station_snapshot);
    assert_eq!(saved.my_pota_refs, visit.references);
    assert_eq!(saved.pota_refs, ["US-0015"]);
    let active = engine
        .get_active_activation(Request::new(GetActiveActivationRequest {}))
        .await?
        .into_inner();
    assert_eq!(active.qso_count, Some(1));
    let details = engine
        .get_activation(Request::new(GetActivationRequest {
            session_id: visit.session_id,
        }))
        .await?
        .into_inner();
    assert_eq!(details.qso_count, Some(1));
    Ok(())
}

#[tokio::test]
async fn activation_owns_local_references_across_full_edit_and_merge() -> TestResult {
    let dir = tempfile::tempdir()?;
    let engine = service(dir.path(), true)?;
    let visit = engine
        .start_activation(Request::new(start()))
        .await?
        .into_inner()
        .session
        .ok_or("visit")?;
    let (log, profile) = engine.runtime.create_context().await?;
    let mut draft = log
        .log_qso_with_station_profile(draft(), profile.as_ref())
        .await?;
    // ADIF has whole seconds. The refresh must match this contact exactly.
    draft.utc_timestamp.as_mut().ok_or("time")?.nanos = 0;
    draft.activation_session_id = None;
    draft.my_pota_refs.clear();
    draft.pota_refs.push("US-0015".into());
    let edited = log.update_qso(draft.clone()).await?;
    assert_eq!(
        edited.activation_session_id.as_ref(),
        Some(&visit.session_id)
    );
    assert_eq!(edited.my_pota_refs, visit.references);
    assert_eq!(edited.pota_refs, ["US-0015"]);
    draft.my_pota_refs.push("US-9999".into());
    assert!(log
        .merge_qso_update(edited.clone(), draft.clone())
        .await
        .is_err());
    assert_eq!(log.get_qso(&edited.local_id).await?, edited);
    draft.comment = Some("Import refresh".into());
    let adif = qsoripper_core::adif::serialize_adi_qsos(&[draft], false);
    let input = qsoripper_core::adif::parse_adi_qsos(&adif).await?;
    let refresh = log.import_adif_qsos(input, None, true).await?;
    assert_eq!(refresh.records_updated, 1);
    let refreshed = log.get_qso(&edited.local_id).await?;
    assert_eq!(refreshed.comment.as_deref(), Some("Import refresh"));
    assert_eq!(
        refreshed.activation_session_id.as_ref(),
        Some(&visit.session_id)
    );
    assert_eq!(refreshed.my_pota_refs, visit.references);
    Ok(())
}

#[tokio::test]
async fn activation_retries_cannot_reverse_a_later_change() -> TestResult {
    let dir = tempfile::tempdir()?;
    let engine = service(dir.path(), true)?;
    let request = start();
    let visit = engine
        .start_activation(Request::new(request.clone()))
        .await?
        .into_inner()
        .session
        .ok_or("missing session")?;
    let stop = |revision| {
        Request::new(StopActivationRequest {
            session_id: visit.session_id.clone(),
            expected_revision: revision,
        })
    };
    assert_failure(engine.stop_activation(stop(0)).await, Code::InvalidArgument);
    let closed = engine
        .stop_activation(stop(1))
        .await?
        .into_inner()
        .session
        .ok_or("closed")?;
    assert_eq!(closed.status(), ActivationStatus::Closed);
    assert!(closed.ended_at.is_some());
    assert_eq!(
        engine
            .stop_activation(stop(1))
            .await?
            .into_inner()
            .session
            .as_ref(),
        Some(&closed)
    );
    assert_eq!(
        engine
            .start_activation(Request::new(request))
            .await?
            .into_inner()
            .session,
        Some(closed)
    );
    assert!(engine
        .get_active_activation(Request::new(GetActiveActivationRequest {}))
        .await?
        .into_inner()
        .session
        .is_none());
    let resume = || {
        Request::new(ResumeActivationRequest {
            session_id: visit.session_id.clone(),
            expected_revision: 2,
        })
    };
    let resumed = engine
        .resume_activation(resume())
        .await?
        .into_inner()
        .session
        .ok_or("resumed")?;
    assert_eq!(resumed.revision, 3);
    assert!(resumed.ended_at.is_none());
    assert_eq!(
        engine
            .resume_activation(resume())
            .await?
            .into_inner()
            .session,
        Some(resumed)
    );
    assert_failure(engine.stop_activation(stop(1)).await, Code::Aborted);
    Ok(())
}

#[tokio::test]
async fn activation_offline_summit_and_historical_membership_do_not_rewrite_locations() -> TestResult
{
    let dir = tempfile::tempdir()?;
    let engine = service(dir.path(), true)?;
    let (log, home) = engine.runtime.create_context().await?;
    let mut contact = draft();
    contact.my_sota_ref = Some("G/LD-003".into());
    contact.sota_ref = Some("W7O/CC-002".into());
    let old = log
        .log_qso_with_station_profile(contact, home.as_ref())
        .await?;
    let visit = engine
        .start_activation(Request::new(StartActivationRequest {
            program: Sota.into(),
            references: vec!["w7o/cc-001".into()],
            ..start()
        }))
        .await?
        .into_inner()
        .session
        .ok_or("summit")?;
    let profile = visit.station_snapshot.as_ref().ok_or("station")?;
    assert!(profile.grid.is_none() && profile.latitude.is_none() && profile.county.is_none());
    let (log, active) = engine.runtime.create_context().await?;
    let saved = log
        .log_qso_with_station_profile(draft(), active.as_ref())
        .await?;
    assert_eq!(saved.my_sota_ref.as_deref(), Some("W7O/CC-001"));
    assert_eq!(saved.station_snapshot, visit.station_snapshot);
    let mut assign = SetQsoActivationRequest {
        local_id: old.local_id.clone(),
        session_id: Some(visit.session_id.clone()),
        ..Default::default()
    };
    assert_failure(
        engine
            .set_qso_activation(Request::new(assign.clone()))
            .await,
        Code::FailedPrecondition,
    );
    assign.replace_local_references = true;
    let linked = engine
        .set_qso_activation(Request::new(assign.clone()))
        .await?
        .into_inner()
        .qso
        .ok_or("linked")?;
    assert_eq!(linked.station_snapshot, old.station_snapshot);
    assert_eq!(linked.my_sota_ref, saved.my_sota_ref);
    assert_eq!(linked.sota_ref, old.sota_ref);
    assert_eq!(
        engine
            .set_qso_activation(Request::new(assign))
            .await?
            .into_inner()
            .qso,
        Some(linked)
    );
    let mut stream = engine
        .export_activation_adif(Request::new(ExportActivationAdifRequest {
            session_id: visit.session_id.clone(),
            include_header: true,
        }))
        .await?
        .into_inner();
    let mut bytes = vec![];
    while let Some(item) = stream.next().await {
        bytes.extend(item?.chunk.ok_or("chunk")?.data);
    }
    let adif = String::from_utf8(bytes)?;
    assert_eq!(adif.matches("<MY_SOTA_REF:10>W7O/CC-001").count(), 2);
    assert!(!adif.contains(&visit.session_id));
    let mut detach = SetQsoActivationRequest {
        local_id: old.local_id.clone(),
        ..Default::default()
    };
    assert_failure(
        engine
            .set_qso_activation(Request::new(detach.clone()))
            .await,
        Code::Aborted,
    );
    detach.expected_session_id = Some(visit.session_id.clone());
    let removed = engine
        .set_qso_activation(Request::new(detach))
        .await?
        .into_inner()
        .qso
        .ok_or("unlinked")?;
    assert!(removed.activation_session_id.is_none());
    assert_eq!(removed.my_sota_ref, saved.my_sota_ref);
    let mut members = engine
        .list_activation_qsos(Request::new(ListActivationQsosRequest {
            session_id: visit.session_id,
            ..Default::default()
        }))
        .await?
        .into_inner();
    assert_eq!(members.next().await.ok_or("membership")??.qso, Some(saved));
    assert!(members.next().await.is_none());
    Ok(())
}

#[tokio::test]
async fn joint_visit_keeps_both_programs_on_one_contact() -> TestResult {
    use qsoripper_core::application::activation::link;
    for (program, first, second) in [
        (Pota, "US-0001", "W7O/CC-001"),
        (Sota, "W7O/CC-001", "US-0001"),
    ] {
        let dir = tempfile::tempdir()?;
        let engine = service(dir.path(), true)?;
        let request = StartActivationRequest {
            program: program.into(),
            references: vec![first.into(), second.into(), "US-0002".into()],
            ..start()
        };
        let visit = engine
            .start_activation(Request::new(request))
            .await?
            .into_inner()
            .session
            .ok_or("missing visit")?;
        let location = visit
            .station_snapshot
            .as_ref()
            .and_then(|s| s.activity_location.as_ref())
            .ok_or("location")?;
        assert_eq!(location.reference, first);
        let mut contact = qsoripper_core::proto::qsoripper::domain::QsoRecord {
            pota_refs: vec!["US-0015".into()],
            sota_ref: Some("W7O/CC-002".into()),
            ..Default::default()
        };
        link(&mut contact, &visit, false)?;
        assert_eq!(contact.my_pota_refs, ["US-0001", "US-0002"]);
        assert_eq!(contact.my_sota_ref.as_deref(), Some("W7O/CC-001"));
        assert_eq!(
            contact.activation_session_id.as_ref(),
            Some(&visit.session_id)
        );
        assert_eq!(contact.pota_refs, ["US-0015"]);
        assert_eq!(contact.sota_ref.as_deref(), Some("W7O/CC-002"));
        contact.my_sota_ref = Some("W7O/CC-009".into());
        assert!(link(&mut contact, &visit, false).is_err());
        link(&mut contact, &visit, true)?;
        assert_eq!(contact.my_sota_ref.as_deref(), Some("W7O/CC-001"));
    }
    Ok(())
}
