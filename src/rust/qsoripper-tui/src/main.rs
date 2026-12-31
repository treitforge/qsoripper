//! Binary entry point for the `QsoRipper` terminal UI.

mod app;
mod conflict;
mod events;
mod extra_fields;
mod form;
mod grpc;
mod portable;
mod reconciliation;
mod safe_create;
mod trash;
mod ui;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::default_trait_access)]
mod safe_create_tests {
    use super::*;

    fn private_tempdir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        dir
    }

    #[tokio::test]
    async fn uncertain_create_retains_frozen_request_and_newer_draft() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = watch::channel(None);
        let (rig_tx, _rig_rx) = watch::channel(true);
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let mut app = App::new(String::new());
        app.form.callsign = "K1FIRST".into();
        spawn_log_qso(&mut app, &tx, &channel);
        let frozen = app.pending_create.as_ref().unwrap().request.clone();
        app.form.callsign = "K1LATER".into();
        app.draft_generation += 1;
        handle_event_with_channel(
            &mut app,
            AppEvent::QsoCreateUnknown,
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        assert_eq!(app.unresolved_creates, vec![frozen.clone()]);
        assert!(app.pending_create.is_none());
        assert_eq!(app.form.callsign, "K1LATER");
        spawn_log_qso(&mut app, &tx, &channel);
        assert_eq!(app.unresolved_creates, vec![frozen]);
    }

    #[tokio::test]
    async fn completed_create_only_blocks_the_saved_callsign_in_a_changed_draft() {
        use qsoripper_core::proto::qsoripper::services::{
            LogQsoOnceDisposition, LogQsoOnceQsoState, LogQsoOnceResponse, LogQsoOnceSyncState,
        };
        for (retry, later_call, state) in [
            (false, "K1FIRST", LogQsoOnceQsoState::Active),
            (true, "K1FIRST", LogQsoOnceQsoState::Active),
            (false, "K2NEXT", LogQsoOnceQsoState::Active),
            (true, "K2NEXT", LogQsoOnceQsoState::Active),
            (true, "K1FIRST", LogQsoOnceQsoState::Deleted),
            (true, "K1FIRST", LogQsoOnceQsoState::Purged),
            (true, "K2NEXT", LogQsoOnceQsoState::Purged),
        ] {
            let (tx, _rx) = mpsc::unbounded_channel();
            let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
            let temp = private_tempdir();
            let mut app = App::new(String::new());
            app.operation_dir = Some(temp.path().into());
            app.form.callsign = "K1FIRST".into();
            spawn_log_qso(&mut app, &tx, &channel);
            let mut pending = app.pending_create.take().unwrap();
            pending.request.expected_logbook_id = uuid::Uuid::new_v4().to_string();
            let original = pending.request.clone();
            safe_create::persist(temp.path(), &original).unwrap();
            app.form.callsign = later_call.into();
            app.form.comment = "Next contact".into();
            app.draft_generation += 1;
            if retry {
                retain_unknown_create(&mut app, pending);
                spawn_log_qso(&mut app, &tx, &channel);
                assert!(app.pending_create.is_none());
                retry_create(&mut app, &tx, &channel);
                assert_eq!(app.pending_create.as_ref().unwrap().request, original);
            } else {
                app.pending_create = Some(pending);
            }
            handle_create_completed(
                &mut app,
                &LogQsoOnceResponse {
                    local_id: uuid::Uuid::new_v4().to_string(),
                    disposition: i32::from(if retry {
                        LogQsoOnceDisposition::Replayed
                    } else {
                        LogQsoOnceDisposition::Inserted
                    }),
                    qso_state: i32::from(state),
                    qrz_sync_state: i32::from(LogQsoOnceSyncState::NotRequested),
                    lotw_sync_state: i32::from(LogQsoOnceSyncState::NotRequested),
                    ..Default::default()
                },
                &tx,
                &channel,
            );
            assert_eq!(app.form.callsign, later_call);
            assert!(app.editing_local_id.is_none());
            let status = &app.status_message.as_ref().unwrap().text;
            assert!(status.contains("K1FIRST"));
            if later_call == "K2NEXT" {
                assert!(status.contains("F10"));
            } else if state == LogQsoOnceQsoState::Active {
                assert!(status.contains("F3"));
            } else {
                assert!(status.contains("Esc"));
                assert!(!status.contains("F3"));
            }
            app.form.callsign = "k1first".into();
            spawn_log_qso(&mut app, &tx, &channel);
            assert!(app.pending_create.is_none());
            app.form.callsign = "K2NEXT".into();
            spawn_log_qso(&mut app, &tx, &channel);
            let next = &app.pending_create.as_ref().unwrap().request;
            assert_ne!(next.operation_id, original.operation_id);
            let next_qso = next.qso.as_ref().unwrap();
            assert_eq!(next_qso.worked_callsign, "K2NEXT");
            assert_eq!(next_qso.comment.as_deref(), Some("Next contact"));
        }
    }

    #[tokio::test]
    async fn normal_save_cannot_repeat_an_unknown_draft_even_after_restart() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = watch::channel(None);
        let (rig_tx, _rig_rx) = watch::channel(true);
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let mut app = App::new(String::new());
        app.form.callsign = "K1FIRST".into();
        spawn_log_qso(&mut app, &tx, &channel);
        let original_form = app.form.clone();
        let mut frozen = app.pending_create.as_ref().unwrap().request.clone();
        frozen.expected_logbook_id = uuid::Uuid::new_v4().to_string();
        app.pending_create.as_mut().unwrap().request = frozen.clone();
        safe_create::persist(temp.path(), &frozen).unwrap();
        handle_event_with_channel(
            &mut app,
            AppEvent::QsoCreateUnknown,
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        app.form.comment = "modified after timeout".into();
        app.draft_generation += 1;
        spawn_log_qso(&mut app, &tx, &channel);
        assert!(app.pending_create.is_none());
        assert_eq!(app.unresolved_creates, vec![frozen.clone()]);
        assert!(app
            .status_message
            .as_ref()
            .unwrap()
            .text
            .contains("UNKNOWN"));

        let mut restarted = App::new(String::new());
        restarted.form = original_form;
        restarted.unresolved_creates = safe_create::load(temp.path()).unwrap();
        spawn_log_qso(&mut restarted, &tx, &channel);
        assert!(restarted.pending_create.is_none());
        assert!(restarted.pending_save.is_none());
        assert_eq!(restarted.unresolved_creates, vec![frozen]);
    }

    #[tokio::test]
    async fn recovery_rejects_a_different_logbook_and_keeps_the_frozen_request() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let mut app = App::new(String::new());
        let request = qsoripper_core::proto::qsoripper::services::LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(Default::default()),
            ..Default::default()
        };
        app.unresolved_creates.push(request.clone());
        app.pending_create = Some(safe_create::PendingCreate {
            request: request.clone(),
            retry: true,
            draft_session: None,
        });
        handle_create_identity(
            &mut app,
            Ok(uuid::Uuid::new_v4().to_string()),
            &tx,
            &channel,
        );
        assert!(app.pending_create.is_none());
        assert_eq!(app.unresolved_creates, vec![request]);
        assert!(app.status_message.unwrap().text.contains("Wrong logbook"));
    }

    #[tokio::test]
    async fn wrong_logbook_does_not_hide_other_pending_operations() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let mut app = App::new(String::new());
        let request = || qsoripper_core::proto::qsoripper::services::LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(Default::default()),
            ..Default::default()
        };
        let first = request();
        let second = request();
        app.unresolved_creates = vec![first.clone(), second.clone()];
        app.pending_create = Some(safe_create::PendingCreate {
            request: first.clone(),
            retry: true,
            draft_session: None,
        });
        handle_create_identity(
            &mut app,
            Ok(second.expected_logbook_id.clone()),
            &tx,
            &channel,
        );
        assert_eq!(app.unresolved_creates, vec![second, first]);
    }

    #[tokio::test]
    async fn replayed_purged_qso_does_not_reset_a_new_draft() {
        use qsoripper_core::proto::qsoripper::services::{
            LogQsoOnceDisposition, LogQsoOnceQsoState, LogQsoOnceResponse, LogQsoOnceSyncState,
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let request = qsoripper_core::proto::qsoripper::services::LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(Default::default()),
            sync_to_qrz: true,
            ..Default::default()
        };
        safe_create::persist(temp.path(), &request).unwrap();
        let mut app = App::new(String::new());
        app.operation_dir = Some(temp.path().into());
        app.form.callsign = "K1LATER".into();
        app.unresolved_creates.push(request.clone());
        app.pending_create = Some(safe_create::PendingCreate {
            request,
            retry: true,
            draft_session: None,
        });
        handle_create_completed(
            &mut app,
            &LogQsoOnceResponse {
                local_id: uuid::Uuid::new_v4().to_string(),
                disposition: i32::from(LogQsoOnceDisposition::Replayed),
                qso_state: i32::from(LogQsoOnceQsoState::Purged),
                qrz_sync_state: i32::from(LogQsoOnceSyncState::Unknown),
                lotw_sync_state: i32::from(LogQsoOnceSyncState::NotRequested),
                ..Default::default()
            },
            &tx,
            &channel,
        );
        assert_eq!(app.form.callsign, "K1LATER");
        assert!(app.unresolved_creates.is_empty());
        assert!(safe_create::load(temp.path()).unwrap().is_empty());
        let status = &app.status_message.unwrap().text;
        assert!(status.contains("purged"));
        assert!(status.contains("remote sync needs review"));
    }

    #[tokio::test]
    async fn definite_remote_failure_accepts_local_save_and_reports_failure() {
        use qsoripper_core::proto::qsoripper::services::{
            LogQsoOnceDisposition, LogQsoOnceQsoState, LogQsoOnceRequest, LogQsoOnceResponse,
            LogQsoOnceSyncState,
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let request = LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(Default::default()),
            sync_to_qrz: true,
            ..Default::default()
        };
        safe_create::persist(temp.path(), &request).unwrap();
        let mut app = App::new(String::new());
        app.operation_dir = Some(temp.path().into());
        app.unresolved_creates.push(request.clone());
        app.pending_create = Some(safe_create::PendingCreate {
            request,
            retry: true,
            draft_session: None,
        });
        handle_create_completed(
            &mut app,
            &LogQsoOnceResponse {
                local_id: uuid::Uuid::new_v4().to_string(),
                disposition: i32::from(LogQsoOnceDisposition::Inserted),
                qso_state: i32::from(LogQsoOnceQsoState::Active),
                qrz_sync_state: i32::from(LogQsoOnceSyncState::Failed),
                lotw_sync_state: i32::from(LogQsoOnceSyncState::NotRequested),
                qrz_sync_error: Some("failed safely".into()),
                ..Default::default()
            },
            &tx,
            &channel,
        );
        assert!(app.unresolved_creates.is_empty());
        assert!(safe_create::load(temp.path()).unwrap().is_empty());
        let message = &app.status_message.as_ref().unwrap().text;
        assert!(message.contains("QRZ upload not sent"));
        assert!(!message.contains("UNKNOWN"));
    }

    #[tokio::test]
    async fn invalid_success_id_keeps_the_recovery_journal() {
        use qsoripper_core::proto::qsoripper::services::{
            LogQsoOnceDisposition, LogQsoOnceQsoState, LogQsoOnceResponse, LogQsoOnceSyncState,
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let request = qsoripper_core::proto::qsoripper::services::LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(Default::default()),
            ..Default::default()
        };
        safe_create::persist(temp.path(), &request).unwrap();
        let mut app = App::new(String::new());
        app.operation_dir = Some(temp.path().into());
        app.unresolved_creates.push(request.clone());
        app.pending_create = Some(safe_create::PendingCreate {
            request: request.clone(),
            retry: true,
            draft_session: None,
        });
        handle_create_completed(
            &mut app,
            &LogQsoOnceResponse {
                local_id: "x".into(),
                disposition: i32::from(LogQsoOnceDisposition::Inserted),
                qso_state: i32::from(LogQsoOnceQsoState::Active),
                qrz_sync_state: i32::from(LogQsoOnceSyncState::NotRequested),
                lotw_sync_state: i32::from(LogQsoOnceSyncState::NotRequested),
                ..Default::default()
            },
            &tx,
            &channel,
        );
        assert_eq!(
            safe_create::load(temp.path()).unwrap(),
            vec![request.clone()]
        );
        assert_eq!(app.unresolved_creates, vec![request]);
        assert!(app.status_message.unwrap().text.contains("UNKNOWN"));
    }

    #[tokio::test]
    async fn manual_end_time_wins_over_the_running_timer() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let mut app = App::new(String::new());
        app.form.callsign = "K1TEST".into();
        app.form.date = "2026-12-03".into();
        app.form.time = "00:00".into();
        app.form.time_off = "00:01".into();
        app.qso_timer_active = true;
        spawn_log_qso(&mut app, &tx, &channel);
        let end = app
            .pending_create
            .unwrap()
            .request
            .qso
            .unwrap()
            .utc_end_timestamp
            .unwrap();
        assert_eq!(
            qsoripper_core::utc::format_minutes(qsoripper_core::utc::from_timestamp(&end).unwrap()),
            "00:01"
        );
    }

    #[test]
    fn timer_end_keeps_the_actual_next_day_and_rejects_future_start() {
        let mut form = LogForm::new();
        form.date = "2026-12-03".into();
        form.time = "23:59".into();
        let mut qso = grpc::build_new_qso(&form, None).unwrap();
        let stop = qsoripper_core::utc::parse_date("2026-12-04")
            .unwrap()
            .with_time(qsoripper_core::utc::parse_minutes("00:01").unwrap())
            .assume_utc();
        apply_timer_end(&mut qso, stop).unwrap();
        assert_eq!(
            qsoripper_core::utc::format_datetime(
                qsoripper_core::utc::from_timestamp(qso.utc_end_timestamp.as_ref().unwrap())
                    .unwrap()
            ),
            "2026-12-04 00:01:00"
        );
        assert!(apply_timer_end(&mut qso, stop - time::Duration::days(2)).is_err());
    }

    #[tokio::test]
    async fn unknown_update_keeps_draft_and_persistent_notice() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = watch::channel(None);
        let (rig_tx, _rig_rx) = watch::channel(true);
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let mut app = App::new(String::new());
        app.form.callsign = "K1TEST".into();
        app.form.comment = "draft".into();
        app.editing_local_id = Some("q1".into());
        app.pending_save = Some((
            app.form.clone(),
            app.editing_local_id.clone(),
            app.draft_generation,
        ));
        handle_event_with_channel(
            &mut app,
            AppEvent::QsoUpdateUnknown,
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        assert_eq!(app.form.comment, "draft");
        assert_eq!(app.editing_local_id.as_deref(), Some("q1"));
        assert_eq!(app.update_unknown.as_deref(), Some("q1"));
        assert!(app.pending_save.is_none());
    }

    #[tokio::test]
    async fn reconciliation_preserves_draft_and_ignores_results_from_an_older_session() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = watch::channel(None);
        let (rig_tx, _rig_rx) = watch::channel(true);
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let mut app = App::new(String::new());
        app.form.callsign = "K1DRAFT".into();
        app.form.notes = "unsaved".into();
        handle_key_with_channel(
            &mut app,
            KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE),
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        let first = app.reconciliation.as_ref().unwrap().session;
        handle_key_with_channel(
            &mut app,
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        handle_key_with_channel(
            &mut app,
            KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE),
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        handle_event_with_channel(
            &mut app,
            AppEvent::UploadsListed {
                session: first,
                result: Ok(("old-book".into(), Vec::new())),
            },
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        assert!(app.reconciliation.as_ref().unwrap().logbook_id.is_none());
        assert_eq!(app.form.callsign, "K1DRAFT");
        assert_eq!(app.form.notes, "unsaved");
    }

    #[tokio::test]
    async fn rejected_recovered_drafts_survive_restart_and_preserve_visible_draft() {
        use qsoripper_core::proto::qsoripper::services::{
            LogQsoOnceDisposition, LogQsoOnceRequest, LogQsoOnceResponse,
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = watch::channel(None);
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let pending_dir = temp.path().join("pending");
        let rejected_dir = temp.path().join("rejected");
        let mut app = App::new(String::new());
        app.operation_dir = Some(pending_dir.clone());
        app.rejected_dir = Some(rejected_dir.clone());
        app.form.callsign = "K1LATER".into();
        for callsign in ["K1FIRST", "K1SECOND"] {
            let mut form = LogForm::new();
            form.callsign = callsign.into();
            let request = LogQsoOnceRequest {
                operation_id: uuid::Uuid::new_v4().to_string(),
                expected_logbook_id: uuid::Uuid::new_v4().to_string(),
                qso: Some(grpc::build_new_qso(&form, None).unwrap()),
                ..Default::default()
            };
            safe_create::persist(&pending_dir, &request).unwrap();
            app.unresolved_creates.push(request.clone());
            app.pending_create = Some(safe_create::PendingCreate {
                request,
                retry: true,
                draft_session: None,
            });
            handle_create_completed(
                &mut app,
                &LogQsoOnceResponse {
                    disposition: i32::from(LogQsoOnceDisposition::Rejected),
                    ..Default::default()
                },
                &tx,
                &channel,
            );
        }
        assert_eq!(app.form.callsign, "K1LATER");
        assert!(safe_create::load(&pending_dir).unwrap().is_empty());
        let recovered = safe_create::load(&rejected_dir).unwrap();
        assert_eq!(recovered.len(), 2);
        let mut restarted = App::new(String::new());
        restarted.rejected_dir = Some(rejected_dir.clone());
        restarted.rejected_creates = recovered;
        let expected = restarted
            .rejected_creates
            .first()
            .unwrap()
            .qso
            .as_ref()
            .unwrap()
            .worked_callsign
            .clone();
        restore_rejected_create(&mut restarted, &lookup_tx);
        assert_eq!(restarted.form.callsign, expected);
        assert!(restarted.editing_local_id.is_none());
        assert_eq!(safe_create::load(&rejected_dir).unwrap().len(), 2);
    }

    #[tokio::test]
    async fn malformed_rejection_keeps_pending_operation() {
        use qsoripper_core::proto::qsoripper::services::{
            LogQsoOnceDisposition, LogQsoOnceRequest, LogQsoOnceResponse,
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let request = LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(Default::default()),
            ..Default::default()
        };
        safe_create::persist(temp.path(), &request).unwrap();
        let mut app = App::new(String::new());
        app.operation_dir = Some(temp.path().into());
        app.unresolved_creates.push(request.clone());
        app.pending_create = Some(safe_create::PendingCreate {
            request: request.clone(),
            retry: true,
            draft_session: None,
        });
        handle_create_completed(
            &mut app,
            &LogQsoOnceResponse {
                disposition: i32::from(LogQsoOnceDisposition::Rejected),
                qrz_sync_error: Some("unexpected".into()),
                ..Default::default()
            },
            &tx,
            &channel,
        );
        assert_eq!(safe_create::load(temp.path()).unwrap(), vec![request]);
        assert_eq!(app.unresolved_creates.len(), 1);
    }

    #[tokio::test]
    async fn rejected_visible_draft_remains_editable_and_durable() {
        use qsoripper_core::proto::qsoripper::services::{
            LogQsoOnceDisposition, LogQsoOnceRequest, LogQsoOnceResponse,
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let mut form = LogForm::new();
        form.callsign = "K1TEST".into();
        let request = LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(grpc::build_new_qso(&form, None).unwrap()),
            ..Default::default()
        };
        safe_create::persist(temp.path(), &request).unwrap();
        let mut app = App::new(String::new());
        app.operation_dir = Some(temp.path().into());
        app.rejected_dir = Some(temp.path().join("rejected"));
        app.form = form;
        app.pending_save = Some((app.form.clone(), None, app.draft_generation));
        app.unresolved_creates.push(request.clone());
        app.pending_create = Some(safe_create::PendingCreate {
            request,
            retry: false,
            draft_session: Some(app.draft_session),
        });
        handle_create_completed(
            &mut app,
            &LogQsoOnceResponse {
                disposition: i32::from(LogQsoOnceDisposition::Rejected),
                ..Default::default()
            },
            &tx,
            &channel,
        );
        assert_eq!(app.form.callsign, "K1TEST");
        assert!(app.pending_save.is_none());
        assert!(app.unresolved_creates.is_empty());
        assert!(safe_create::load(temp.path()).unwrap().is_empty());
        assert_eq!(
            safe_create::load(&temp.path().join("rejected"))
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn restoring_rejected_draft_requires_confirmation_before_replacing_another() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = watch::channel(None);
        let (rig_tx, _rig_rx) = watch::channel(true);
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let mut form = LogForm::new();
        form.callsign = "K1SAVED".into();
        let request = qsoripper_core::proto::qsoripper::services::LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(grpc::build_new_qso(&form, None).unwrap()),
            ..Default::default()
        };
        safe_create::persist(temp.path(), &request).unwrap();
        let mut app = App::new(String::new());
        app.rejected_dir = Some(temp.path().into());
        app.rejected_creates.push(request);
        app.form.callsign = "K1LATER".into();
        let press = |code| KeyEvent::new(code, KeyModifiers::NONE);
        handle_key_with_channel(
            &mut app,
            press(KeyCode::F(9)),
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        assert!(app.pending_rejected_load);
        handle_key_with_channel(
            &mut app,
            press(KeyCode::Char('n')),
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        assert_eq!(app.form.callsign, "K1LATER");
        assert_eq!(safe_create::load(temp.path()).unwrap().len(), 1);
        handle_key_with_channel(
            &mut app,
            press(KeyCode::F(9)),
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        handle_key_with_channel(
            &mut app,
            press(KeyCode::Char('y')),
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        assert_eq!(app.form.callsign, "K1SAVED");
        assert_eq!(safe_create::load(temp.path()).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn restored_rejection_is_retained_across_restart_and_replacement() {
        let (lookup_tx, _lookup_rx) = watch::channel(None);
        let temp = private_tempdir();
        let mut form = LogForm::new();
        form.callsign = "K1SAVED".into();
        let request = qsoripper_core::proto::qsoripper::services::LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(grpc::build_new_qso(&form, None).unwrap()),
            ..Default::default()
        };
        safe_create::persist(temp.path(), &request).unwrap();
        let mut app = App::new(String::new());
        app.rejected_dir = Some(temp.path().into());
        app.rejected_creates = safe_create::load(temp.path()).unwrap();
        restore_rejected_create(&mut app, &lookup_tx);
        assert_eq!(app.form.callsign, "K1SAVED");
        assert_eq!(
            safe_create::load(temp.path()).unwrap(),
            vec![request.clone()]
        );
        reset_saved_form(&mut app);
        app.form.callsign = "K1LATER".into();
        assert_eq!(safe_create::load(temp.path()).unwrap(), vec![request]);
    }

    #[tokio::test]
    async fn recovered_ft4_and_precise_end_time_survive_unchanged_create() {
        use qsoripper_core::proto::qsoripper::domain::Mode;
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = watch::channel(None);
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let rejected_dir = temp.path().join("rejected");
        let mut form = LogForm::new();
        form.callsign = "K1FT4".into();
        form.mode_idx = MODES.iter().position(|mode| *mode == "FT4").unwrap();
        let mut qso = grpc::build_new_qso(&form, None).unwrap();
        qso.utc_end_timestamp = Some(prost_types::Timestamp {
            seconds: 1_800_000_123,
            nanos: 123_000_000,
        });
        let request = qsoripper_core::proto::qsoripper::services::LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(qso.clone()),
            ..Default::default()
        };
        let identity = request.expected_logbook_id.clone();
        safe_create::persist(&rejected_dir, &request).unwrap();
        let mut app = App::new(String::new());
        app.rejected_dir = Some(rejected_dir.clone());
        app.operation_dir = Some(temp.path().join("pending"));
        app.rejected_creates.push(request);
        restore_rejected_create(&mut app, &lookup_tx);
        assert_eq!(app.form.mode_str(), "FT4");
        spawn_log_qso(&mut app, &tx, &channel);
        let frozen = app
            .pending_create
            .as_ref()
            .unwrap()
            .request
            .qso
            .as_ref()
            .unwrap();
        assert_eq!(frozen.mode, i32::from(Mode::Mfsk));
        assert_eq!(frozen.submode.as_deref(), Some("FT4"));
        assert_eq!(frozen.utc_end_timestamp, qso.utc_end_timestamp);
        assert_eq!(safe_create::load(&rejected_dir).unwrap().len(), 1);
        handle_create_identity(&mut app, Ok(identity), &tx, &channel);
        let pending = safe_create::load(&temp.path().join("pending")).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(
            pending
                .first()
                .unwrap()
                .qso
                .as_ref()
                .unwrap()
                .utc_end_timestamp,
            qso.utc_end_timestamp
        );
        assert!(safe_create::load(&rejected_dir).unwrap().is_empty());
    }

    #[tokio::test]
    async fn visible_rejected_draft_keeps_original_values_when_another_field_changes() {
        use qsoripper_core::proto::qsoripper::services::{
            LogQsoOnceDisposition, LogQsoOnceRequest, LogQsoOnceResponse,
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let mut form = LogForm::new();
        form.callsign = "K1TEST".into();
        form.mode_idx = MODES.iter().position(|mode| *mode == "PSK31").unwrap();
        let mut qso = grpc::build_new_qso(&form, None).unwrap();
        qso.utc_end_timestamp = Some(prost_types::Timestamp {
            seconds: 1_800_000_123,
            nanos: 123_000_000,
        });
        let request = LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(qso.clone()),
            ..Default::default()
        };
        safe_create::persist(temp.path(), &request).unwrap();
        let mut app = App::new(String::new());
        app.operation_dir = Some(temp.path().into());
        app.rejected_dir = Some(temp.path().join("rejected"));
        app.form = form;
        app.pending_save = Some((app.form.clone(), None, app.draft_generation));
        app.unresolved_creates.push(request.clone());
        app.pending_create = Some(safe_create::PendingCreate {
            request,
            retry: false,
            draft_session: Some(app.draft_session),
        });
        handle_create_completed(
            &mut app,
            &LogQsoOnceResponse {
                disposition: i32::from(LogQsoOnceDisposition::Rejected),
                ..Default::default()
            },
            &tx,
            &channel,
        );
        app.form.comment = "corrected".into();
        spawn_log_qso(&mut app, &tx, &channel);
        let frozen = app
            .pending_create
            .as_ref()
            .unwrap()
            .request
            .qso
            .as_ref()
            .unwrap();
        assert_eq!(frozen.submode.as_deref(), Some("PSK31"));
        assert_eq!(frozen.utc_end_timestamp, qso.utc_end_timestamp);
        assert_eq!(frozen.comment.as_deref(), Some("corrected"));
    }

    #[tokio::test]
    async fn recovered_draft_is_not_staged_in_a_different_logbook() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = watch::channel(None);
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let rejected_dir = temp.path().join("rejected");
        let mut form = LogForm::new();
        form.callsign = "K1TEST".into();
        let request = qsoripper_core::proto::qsoripper::services::LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(grpc::build_new_qso(&form, None).unwrap()),
            ..Default::default()
        };
        safe_create::persist(&rejected_dir, &request).unwrap();
        let mut app = App::new(String::new());
        app.operation_dir = Some(temp.path().join("pending"));
        app.rejected_dir = Some(rejected_dir.clone());
        app.rejected_creates.push(request.clone());
        restore_rejected_create(&mut app, &lookup_tx);
        spawn_log_qso(&mut app, &tx, &channel);
        handle_create_identity(
            &mut app,
            Ok(uuid::Uuid::new_v4().to_string()),
            &tx,
            &channel,
        );
        assert!(!temp.path().join("pending").exists());
        assert_eq!(safe_create::load(&rejected_dir).unwrap(), vec![request]);
        assert!(app.pending_create.is_none());
    }

    #[tokio::test]
    async fn discarding_rejected_draft_requires_confirmation() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = watch::channel(None);
        let (rig_tx, _rig_rx) = watch::channel(true);
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let request = qsoripper_core::proto::qsoripper::services::LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(Default::default()),
            ..Default::default()
        };
        safe_create::persist(temp.path(), &request).unwrap();
        let mut app = App::new(String::new());
        app.rejected_dir = Some(temp.path().into());
        app.rejected_creates.push(request.clone());
        let press = |code| KeyEvent::new(code, KeyModifiers::NONE);
        handle_key_with_channel(
            &mut app,
            press(KeyCode::F(12)),
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        assert!(app.pending_rejected_discard);
        handle_key_with_channel(
            &mut app,
            press(KeyCode::Char('n')),
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        assert_eq!(safe_create::load(temp.path()).unwrap(), vec![request]);
        handle_key_with_channel(
            &mut app,
            press(KeyCode::F(12)),
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        handle_key_with_channel(
            &mut app,
            press(KeyCode::Char('y')),
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        assert!(safe_create::load(temp.path()).unwrap().is_empty());
    }

    #[tokio::test]
    async fn oversized_request_is_not_sent() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let mut app = App::new(String::new());
        app.operation_dir = Some(temp.path().join("pending"));
        app.form.callsign = "K1TEST".into();
        app.form.notes = "x".repeat(4 * 1024 * 1024);
        let qso = grpc::build_new_qso(&app.form, None).unwrap();
        app.pending_save = Some((app.form.clone(), None, app.draft_generation));
        app.pending_create = Some(safe_create::PendingCreate {
            request: qsoripper_core::proto::qsoripper::services::LogQsoOnceRequest {
                operation_id: uuid::Uuid::new_v4().to_string(),
                expected_logbook_id: String::new(),
                qso: Some(qso),
                ..Default::default()
            },
            retry: false,
            draft_session: Some(app.draft_session),
        });
        handle_create_identity(
            &mut app,
            Ok(uuid::Uuid::new_v4().to_string()),
            &tx,
            &channel,
        );
        assert!(app.pending_create.is_none());
        assert!(app.unresolved_creates.is_empty());
        assert!(!app.operation_dir.as_ref().unwrap().exists());
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn retry_completion_preserves_changes_in_the_extra_field_editor() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use qsoripper_core::proto::qsoripper::services::{
            LogQsoOnceDisposition, LogQsoOnceQsoState, LogQsoOnceRequest, LogQsoOnceResponse,
            LogQsoOnceSyncState,
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = watch::channel(None);
        let (rig_tx, _rig_rx) = watch::channel(true);
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let temp = private_tempdir();
        let request = LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(Default::default()),
            ..Default::default()
        };
        safe_create::persist(temp.path(), &request).unwrap();
        let mut app = App::new(String::new());
        app.operation_dir = Some(temp.path().into());
        app.form.callsign = "K1TEST".into();
        app.unresolved_draft_generations.push((
            request.operation_id.clone(),
            app.draft_generation,
            app.draft_session,
        ));
        app.unresolved_creates.push(request.clone());
        app.pending_create = Some(safe_create::PendingCreate {
            request,
            retry: true,
            draft_session: None,
        });
        app.extra_fields_editor = Some(extra_fields::ExtraFieldsEditor::new(
            &std::collections::HashMap::new(),
        ));
        handle_key_with_channel(
            &mut app,
            KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
            &channel,
            &tx,
            &lookup_tx,
            &rig_tx,
        );
        assert!(app.draft_generation > 0);
        handle_create_completed(
            &mut app,
            &LogQsoOnceResponse {
                local_id: uuid::Uuid::new_v4().to_string(),
                disposition: i32::from(LogQsoOnceDisposition::Replayed),
                qso_state: i32::from(LogQsoOnceQsoState::Active),
                qrz_sync_state: i32::from(LogQsoOnceSyncState::NotRequested),
                lotw_sync_state: i32::from(LogQsoOnceSyncState::NotRequested),
                ..Default::default()
            },
            &tx,
            &channel,
        );
        assert_eq!(app.form.callsign, "K1TEST");
        assert!(app.extra_fields_editor.is_some());
    }
}

use anyhow::Context;
use std::io;

use crossterm::{
    cursor::Show,
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use tokio::sync::{mpsc, watch};

use app::App;
use events::{
    spawn_clock_task, spawn_engine_health_task, spawn_key_task, spawn_lookup_task,
    spawn_rig_poll_task, spawn_space_weather_task, AppEvent,
};
use form::{AdvancedTab, Field, LogForm, BANDS, MODES};

const ENGINE_ENV_VAR: &str = "QSORIPPER_ENGINE";
const ENDPOINT_ENV_VAR: &str = "QSORIPPER_ENDPOINT";
const DEFAULT_RUST_ENDPOINT: &str = "http://127.0.0.1:50051";
const DEFAULT_DOTNET_ENDPOINT: &str = "http://127.0.0.1:50052";

struct PanicCleanupGuard<F: FnMut()> {
    cleanup: F,
    armed: bool,
}

impl<F: FnMut()> PanicCleanupGuard<F> {
    fn new(cleanup: F) -> Self {
        Self {
            cleanup,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl<F: FnMut()> Drop for PanicCleanupGuard<F> {
    fn drop(&mut self) {
        if self.armed {
            (self.cleanup)();
        }
    }
}

/// Application entry point.
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args
        .iter()
        .skip(1)
        .any(|arg| matches!(arg.as_str(), "--help" | "-h"))
    {
        println!("QsoRipper TUI\n\nUsage: qsoripper-tui [--engine <ENGINE>] [--endpoint <URL>]\n\nEngines: rust, rust-tonic, local-rust, dotnet, dotnet-aspnet, local-dotnet, managed\nAn explicit endpoint overrides the selected engine's default endpoint.\n\nOptions:\n  -h, --help     Show this help\n  -V, --version  Show version");
        return Ok(());
    }
    if args
        .iter()
        .skip(1)
        .any(|arg| matches!(arg.as_str(), "--version" | "-V"))
    {
        println!("qsoripper-tui {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    validate_arguments(&args, std::env::var(ENGINE_ENV_VAR).ok().as_deref())
        .map_err(anyhow::Error::msg)?;
    let endpoint = parse_endpoint_arg();

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let mut panic_cleanup = PanicCleanupGuard::new(|| {
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = execute!(stdout, LeaveAlternateScreen, Show);
    });
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let result = Box::pin(run(&mut terminal, endpoint)).await;

    panic_cleanup.disarm();
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    result
}

/// Parse `--engine <id>` / `--endpoint <url>` from `argv`, using env overrides first.
fn parse_endpoint_arg() -> String {
    resolve_endpoint_from_args_and_env(std::env::args(), |key| std::env::var(key).ok())
}

fn validate_arguments(args: &[String], engine_env: Option<&str>) -> Result<(), String> {
    let mut engine = engine_env.unwrap_or("rust");
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--launcher-id" => {
                if iter
                    .next()
                    .is_none_or(|id| uuid::Uuid::try_parse(id).is_err())
                {
                    return Err("Invalid launcher ID.".into());
                }
            }
            "--engine" | "--endpoint" => {
                let value = iter
                    .next()
                    .filter(|v| !v.starts_with('-'))
                    .ok_or_else(|| format!("{arg} requires a value"))?;
                if arg == "--engine" {
                    engine = value;
                }
            }
            _ => return Err(format!("Unknown argument: {arg}. Use --help for usage.")),
        }
    }
    if default_endpoint_for_engine(engine).is_none() {
        return Err(format!(
            "Unknown engine: {engine}. Use --help for supported engines."
        ));
    }
    Ok(())
}

fn clear_lookup_owned_fields(app: &mut App) {
    for field in app.lookup_owned_fields.drain(..) {
        match field {
            Field::Qth => app.form.qth.clear(),
            Field::WorkedName => app.form.worked_name.clear(),
            Field::WorkedGrid => app.form.worked_grid.clear(),
            Field::WorkedCountry => app.form.worked_country.clear(),
            Field::WorkedCqZone => app.form.worked_cq_zone.clear(),
            Field::WorkedDxcc => app.form.worked_dxcc.clear(),
            _ => {}
        }
    }
    app.lookup_result = None;
}

fn resolve_endpoint_from_args_and_env<I, F>(args: I, env_lookup: F) -> String
where
    I: IntoIterator<Item = String>,
    F: Fn(&str) -> Option<String>,
{
    let mut engine = env_lookup(ENGINE_ENV_VAR).unwrap_or_else(|| "rust".to_string());
    let mut endpoint = env_lookup(ENDPOINT_ENV_VAR);
    let mut endpoint_explicit = endpoint.is_some();
    let mut iter = args.into_iter();
    let _ = iter.next();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--engine" => {
                if let Some(next) = iter.next() {
                    engine = next;
                    if !endpoint_explicit {
                        endpoint = default_endpoint_for_engine(engine.as_str()).map(str::to_string);
                    }
                }
            }
            "--endpoint" => {
                if let Some(next) = iter.next() {
                    endpoint = Some(next);
                    endpoint_explicit = true;
                }
            }
            _ => {}
        }
    }

    endpoint.unwrap_or_else(|| {
        default_endpoint_for_engine(engine.as_str())
            .unwrap_or(DEFAULT_RUST_ENDPOINT)
            .to_string()
    })
}

fn default_endpoint_for_engine(engine: &str) -> Option<&'static str> {
    match engine.to_ascii_lowercase().as_str() {
        "rust" | "rust-tonic" | "local-rust" => Some(DEFAULT_RUST_ENDPOINT),
        "dotnet" | "dotnet-aspnet" | "local-dotnet" | "managed" => Some(DEFAULT_DOTNET_ENDPOINT),
        _ => None,
    }
}

/// Main run loop — creates the app, spawns background tasks, and drives the event loop.
async fn run<B: ratatui::backend::Backend>(
    terminal: &mut Terminal<B>,
    endpoint: String,
) -> anyhow::Result<()> {
    let (event_tx, mut event_rx) = mpsc::unbounded_channel::<AppEvent>();
    let (lookup_tx, lookup_rx) = watch::channel(None);
    let (rig_enabled_tx, rig_enabled_rx) = watch::channel(true);

    let mut app = App::new(endpoint);
    match safe_create::operation_directory().and_then(|dir| {
        let operations = safe_create::load(&dir)?;
        let rejected_dir = safe_create::rejected_directory(&dir)?;
        let rejected = safe_create::load(&rejected_dir)?;
        Ok((dir, operations, rejected_dir, rejected))
    }) {
        Ok((dir, operations, rejected_dir, rejected)) => {
            app.operation_dir = Some(dir);
            app.unresolved_creates = operations;
            app.rejected_dir = Some(rejected_dir);
            app.rejected_creates = rejected;
        }
        Err(error) => app.operation_storage_error = Some(error.to_string()),
    }
    let channel = grpc::create_channel(&app.endpoint)?;

    // One-shot startup probe so the header reflects engine reachability before
    // the first periodic tick of the health task fires.
    app.engine_status = events::probe_engine_health(channel.clone()).await;

    spawn_key_task(event_tx.clone());
    spawn_clock_task(event_tx.clone());
    spawn_lookup_task(lookup_rx, event_tx.clone(), channel.clone());
    spawn_rig_poll_task(rig_enabled_rx, event_tx.clone(), channel.clone());
    spawn_space_weather_task(event_tx.clone(), channel.clone());
    spawn_engine_health_task(channel.clone(), event_tx.clone());

    // Prefetch recent QSOs on startup.
    refresh_logbook(&mut app, &event_tx, &channel);
    app.portable.check(
        portable::Remote {
            channel: &channel,
            events: &event_tx,
        },
        true,
    );

    terminal.draw(|f| ui::render_ui(&app, f))?;

    while app.running {
        if let Some(event) = event_rx.recv().await {
            if let AppEvent::RecentQsos(qsos) = &event {
                if same_qso_records(&app.recent_qsos, qsos) && selection_valid(&app) {
                    complete_refresh(&mut app, &event_tx, &channel);
                    continue;
                }
            }
            let size = terminal.size()?;
            app.terminal_too_small = size.width < 80 || size.height < 24;
            app.terminal_height = size.height;
            handle_event_with_channel(
                &mut app,
                event,
                &channel,
                &event_tx,
                &lookup_tx,
                &rig_enabled_tx,
            );
            app.expire_status();
            portable::Portable::after_event(
                &mut app,
                portable::Remote {
                    channel: &channel,
                    events: &event_tx,
                },
            );
            terminal.draw(|f| ui::render_ui(&app, f))?;
        }
    }

    Ok(())
}

/// Dispatch a single [`AppEvent`] to the appropriate handler.
#[expect(clippy::too_many_lines, reason = "event routing is kept together")]
fn handle_event_with_channel(
    app: &mut App,
    event: AppEvent,
    channel: &tonic::transport::Channel,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    lookup_tx: &crate::events::LookupSender,
    rig_enabled_tx: &watch::Sender<bool>,
) {
    match event {
        AppEvent::Portable(message) => portable::Portable::receive(
            app,
            *message,
            portable::Remote {
                channel,
                events: event_tx,
            },
        ),
        AppEvent::Key(key) => {
            handle_key_with_channel(app, key, channel, event_tx, lookup_tx, rig_enabled_tx);
        }
        AppEvent::Tick => {
            app.utc_now = qsoripper_core::utc::format_datetime(time::OffsetDateTime::now_utc());
            if app.last_refresh.elapsed() >= std::time::Duration::from_secs(30) {
                refresh_logbook(app, event_tx, channel);
            }
        }
        AppEvent::LookupResult {
            callsign,
            generation,
            result,
        } => {
            if generation == app.lookup_generation
                && app
                    .form
                    .callsign
                    .trim()
                    .eq_ignore_ascii_case(callsign.trim())
            {
                app.lookup_pending = false;
                match result {
                    Ok(Some(info)) => {
                        if let (Some(id), Some(name)) =
                            (app.editing_local_id.as_deref(), info.name.as_ref())
                        {
                            if let Some(qso) = app.recent_qsos.iter_mut().find(|qso| {
                                qso.local_id == id
                                    && qso.callsign.eq_ignore_ascii_case(&callsign)
                                    && qso.name.is_none()
                            }) {
                                qso.name = Some(name.clone());
                                app.invalidate_qso_filter();
                            }
                        }
                        apply_lookup_result(app, Some(info));
                    }
                    Ok(None) => {
                        clear_lookup_owned_fields(app);
                        if callsign.trim().len() >= 3 {
                            app.set_status("Callsign not found");
                        }
                    }
                    Err(error) => {
                        clear_lookup_owned_fields(app);
                        app.set_error(error);
                    }
                }
            }
        }
        AppEvent::RecentQsosFailed(error) => {
            complete_refresh(app, event_tx, channel);
            app.set_error(format!("Unable to load QSOs: {error}"));
        }
        AppEvent::SpaceWeather(sw) => {
            if sw.is_some() {
                app.space_weather = sw;
            }
        }
        AppEvent::RigSnapshot(rig) => {
            apply_rig_snapshot(app, rig);
        }
        #[cfg(test)]
        AppEvent::QsoLogged(local_id) => {
            app.set_status(format!("QSO logged: {local_id}"));
            if pending_save_matches_form(app) {
                reset_saved_form(app);
            }
            refresh_recent_qsos(app, event_tx, channel);
        }
        #[cfg(test)]
        AppEvent::QsoLogFailed(err) => {
            app.pending_save = None;
            app.pending_create = None;
            app.set_error(format!("Log failed: {err}"));
        }
        AppEvent::QsoCreateIdentity(result) => {
            handle_create_identity(app, result, event_tx, channel);
        }
        AppEvent::QsoCreateUnknown => {
            if let Some(pending) = app.pending_create.take() {
                retain_unknown_create(app, pending);
            }
        }
        AppEvent::QsoCreateCompleted(response) => {
            handle_create_completed(app, &response, event_tx, channel);
        }
        AppEvent::QsoUpdateCommitted { submitted, stored } => {
            if app.update_unknown.as_deref() == Some(stored.local_id.as_str()) {
                app.update_unknown = None;
            }
            app.set_status(format!("QSO updated: {}", stored.worked_callsign));
            app.conflict_review = None;
            if let Some((submitted_form, id, generation)) = app.pending_save.take() {
                if app.draft_generation == generation && app.editing_local_id == id {
                    reset_saved_form(app);
                } else if id.as_ref() == app.editing_local_id.as_ref() && id.is_some() {
                    // Later edits were made against the submitted version, not the merged response.
                    app.editing_initial_form = Some(submitted_form);
                    app.editing_source_record = Some(*submitted);
                }
            }
            refresh_recent_qsos(app, event_tx, channel);
        }
        AppEvent::QsoUpdateConflict {
            base,
            desired,
            conflict,
        } => {
            if app.update_unknown.as_deref() == Some(desired.local_id.as_str()) {
                app.update_unknown = None;
            }
            if let Some((form, id, generation)) = app.pending_save.take() {
                match conflict::ConflictReview::new(
                    *base, *desired, *conflict, form, id, generation,
                ) {
                    Ok(review) => {
                        app.status_message = None;
                        app.conflict_review = Some(review);
                    }
                    Err(error) => app.set_error(format!("Cannot review conflict: {error}")),
                }
            }
        }
        AppEvent::QsoUpdateFailed(err) => {
            app.pending_save = None;
            app.set_error(format!("Update failed: {err}"));
        }
        AppEvent::QsoUpdateUnknown => {
            app.update_unknown = app
                .pending_save
                .take()
                .and_then(|(_, id, _)| id)
                .or_else(|| app.update_unknown.clone());
            app.set_error("QSO update UNKNOWN. Draft retained; save again to check");
        }
        AppEvent::UploadsListed { session, result } => {
            if let Some(state) = app
                .reconciliation
                .as_mut()
                .filter(|state| state.session == session)
            {
                match result {
                    Ok((id, uploads)) => state.listed(id, uploads),
                    Err(error) => state.failed(error),
                }
            }
        }
        AppEvent::UploadResolved { session, result } => {
            if let Some(state) = app
                .reconciliation
                .as_mut()
                .filter(|state| state.session == session)
            {
                match result {
                    Ok(()) => {
                        state.message = "Decision recorded. Refreshing...".into();
                        spawn_upload_list(session, state.logbook_id.clone(), event_tx, channel);
                    }
                    Err(error) => state.failed(error),
                }
            }
        }
        AppEvent::TrashListed(generation, rows) => app.trash.listed(generation, rows),
        AppEvent::RestoreFinished(success) => {
            app.trash.restored(success);
            refresh_logbook(app, event_tx, channel);
        }
        AppEvent::QsoDeleted(local_id) => {
            app.delete_inflight = false;
            app.set_status(format!("QSO {local_id} moved to trash"));
            app.delete_candidate_id = None;
            app.view = app::View::LogEntry;
            app.qso_list_focused = false;
            app.qso_selected = None;
            refresh_logbook(app, event_tx, channel);
        }
        AppEvent::QsoDeleteFailed => {
            app.delete_inflight = false;
            app.set_error("Delete unconfirmed. Check the log and trash before retrying.");
            app.delete_candidate_id = None;
            app.view = app::View::LogEntry;
            refresh_logbook(app, event_tx, channel);
        }
        AppEvent::PurgeFinished(count) => {
            app.trash.purged(count);
            refresh_logbook(app, event_tx, channel);
        }
        AppEvent::RecentQsos(qsos) => {
            complete_refresh(app, event_tx, channel);
            if same_qso_records(&app.recent_qsos, &qsos) && selection_valid(app) {
                return;
            }
            cancel_changed_delete(app, &qsos);
            let selected_id = app.qso_selected.and_then(|index| {
                app.filtered_qsos()
                    .get(index)
                    .map(|qso| qso.local_id.clone())
            });
            app.recent_qsos = qsos;
            app.invalidate_qso_filter();
            if let Some(id) = selected_id {
                if let Some(index) = app
                    .filtered_qsos()
                    .iter()
                    .position(|qso| qso.local_id == id)
                {
                    app.qso_selected = Some(index);
                }
            }
            // Clamp selection to the new filtered length.
            let max = app.filtered_qsos().len().saturating_sub(1);
            if let Some(sel) = app.qso_selected {
                if sel > max {
                    app.qso_selected = if app.filtered_qsos().is_empty() {
                        None
                    } else {
                        Some(max)
                    };
                }
            }
        }
        AppEvent::EngineHealth(status) => {
            if app.engine_status != status {
                app.engine_status = status;
            }
        }
    }
}

fn pending_save_matches_form(app: &mut App) -> bool {
    app.pending_save
        .take()
        .is_some_and(|(_, editing_id, generation)| {
            app.draft_generation == generation && app.editing_local_id == editing_id
        })
}

fn handle_conflict_key(
    app: &mut App,
    key: crossterm::event::KeyEvent,
    channel: &tonic::transport::Channel,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
) {
    use crossterm::event::KeyCode;
    use qsoripper_core::proto::qsoripper::services::QsoMergeChoice;

    if app.pending_save.is_some() {
        return;
    }
    if matches!(key.code, KeyCode::Esc) {
        app.conflict_review = None;
        app.set_status("Conflict canceled; draft retained");
        return;
    }
    let Some(review) = &mut app.conflict_review else {
        return;
    };
    match key.code {
        KeyCode::Up | KeyCode::BackTab => {
            review.selected = review.selected.saturating_sub(1);
            review.scroll = 0;
        }
        KeyCode::Down | KeyCode::Tab => {
            review.selected = review
                .selected
                .saturating_add(1)
                .min(review.groups.len().saturating_sub(1));
            review.scroll = 0;
        }
        KeyCode::PageUp => review.scroll = review.scroll.saturating_sub(5),
        KeyCode::PageDown => review.scroll = review.scroll.saturating_add(5),
        KeyCode::Char('1' | '2') => {
            if let Some(choice) = review.choices.get_mut(review.selected) {
                *choice = Some(if key.code == KeyCode::Char('1') {
                    QsoMergeChoice::Current
                } else {
                    QsoMergeChoice::Draft
                });
                app.status_message = None;
            }
        }
        KeyCode::Enter if !review.groups.is_empty() => {
            let Some(choices) = review.resolutions() else {
                app.set_error("Choose current or yours for each conflict");
                return;
            };
            let base = review.base.clone();
            let desired = review.desired.clone();
            let current = review.current.clone();
            app.pending_save = Some((
                review.saved_form.clone(),
                review.editing_id.clone(),
                review.generation,
            ));
            app.status_message = None;
            let channel = channel.clone();
            let tx = event_tx.clone();
            tokio::spawn(async move {
                match Box::pin(grpc::submit_merge(
                    channel,
                    base,
                    desired,
                    Some(current),
                    choices,
                ))
                .await
                {
                    Ok(grpc::MergeOutcome::Updated { submitted, stored }) => {
                        let _ = tx.send(AppEvent::QsoUpdateCommitted { submitted, stored });
                    }
                    Ok(grpc::MergeOutcome::Conflict {
                        base,
                        desired,
                        conflict,
                    }) => {
                        let _ = tx.send(AppEvent::QsoUpdateConflict {
                            base,
                            desired,
                            conflict,
                        });
                    }
                    Err(error) => {
                        let event = if error.is::<grpc::UpdateOutcomeUnknown>() {
                            AppEvent::QsoUpdateUnknown
                        } else {
                            AppEvent::QsoUpdateFailed(error.to_string())
                        };
                        let _ = tx.send(event);
                    }
                }
            });
        }
        _ => {}
    }
}

fn reset_saved_form(app: &mut App) {
    let band_idx = app.form.band_idx;
    let mode_idx = app.form.mode_idx;
    let frequency_mhz = std::mem::take(&mut app.form.frequency_mhz);
    let rig_split = (app.rig_control_enabled && app.editing_local_id.is_none())
        .then(|| app.last_rig_split.clone())
        .flatten();
    app.draft_generation = app.draft_generation.wrapping_add(1);
    app.draft_session = app.draft_session.wrapping_add(1);
    app.form = LogForm::new();
    app.last_auto_rig_tx_power = None;
    app.form.band_idx = band_idx;
    app.form.mode_idx = mode_idx;
    app.form.on_band_change();
    app.form.on_mode_change();
    app.form.frequency_mhz = frequency_mhz;
    if let Some((frequency_rx_hz, band_rx)) = rig_split {
        app.form.rig_frequency_rx_hz = frequency_rx_hz;
        app.form.rig_band_rx = band_rx;
    } else {
        app.last_rig_split = None;
    }
    app.lookup_result = None;
    app.lookup_pending = false;
    app.lookup_generation = app.lookup_generation.wrapping_add(1);
    app.lookup_owned_fields.clear();
    app.lookup_manual_fields.clear();
    app.editing_local_id = None;
    app.editing_initial_form = None;
    app.editing_source_record = None;
    app.reset_timer();
}

#[cfg(test)]
fn handle_event(
    app: &mut App,
    event: AppEvent,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    lookup_tx: &crate::events::LookupSender,
    rig_enabled_tx: &watch::Sender<bool>,
    endpoint: &str,
) {
    let endpoint = if endpoint.is_empty() {
        DEFAULT_RUST_ENDPOINT
    } else {
        endpoint
    };
    let Ok(channel) = grpc::create_channel(endpoint) else {
        return;
    };
    handle_event_with_channel(app, event, &channel, event_tx, lookup_tx, rig_enabled_tx);
}

/// Apply a callsign-lookup result to the app state.
///
/// Discards stale results: if the user typed a new callsign while the previous lookup
/// was in-flight, the returned callsign will no longer match the current input and the
/// result is silently dropped.
fn apply_lookup_result(app: &mut App, result: Option<app::CallsignInfo>) {
    if app.editing_local_id.is_some() {
        app.lookup_result = result;
        return;
    }

    if let Some(ref info) = result {
        if app.form.qth.is_empty() && !app.lookup_manual_fields.contains(&Field::Qth) {
            if let Some(ref qth) = info.qth {
                app.form.qth.clone_from(qth);
                app.lookup_owned_fields.push(Field::Qth);
            }
        }
        if app.form.worked_name.is_empty() && !app.lookup_manual_fields.contains(&Field::WorkedName)
        {
            if let Some(ref name) = info.name {
                app.form.worked_name.clone_from(name);
                app.lookup_owned_fields.push(Field::WorkedName);
            }
        }
        if grpc::allow_lookup_grid(&app.form.callsign)
            && app.form.worked_sites.trim().is_empty()
            && app
                .editing_source_record
                .as_ref()
                .is_none_or(|record| record.pota_refs.is_empty() && record.sota_ref.is_none())
            && app.form.worked_grid.is_empty()
            && !app.lookup_manual_fields.contains(&Field::WorkedGrid)
        {
            if let Some(ref grid) = info.grid {
                app.form.worked_grid.clone_from(grid);
                app.lookup_owned_fields.push(Field::WorkedGrid);
            }
        }
        if app.form.worked_country.is_empty()
            && !app.lookup_manual_fields.contains(&Field::WorkedCountry)
        {
            if let Some(ref country) = info.country {
                app.form.worked_country.clone_from(country);
                app.lookup_owned_fields.push(Field::WorkedCountry);
            }
        }
        if app.form.worked_cq_zone.is_empty()
            && !app.lookup_manual_fields.contains(&Field::WorkedCqZone)
        {
            if let Some(cq_zone) = info.cq_zone {
                app.form.worked_cq_zone = cq_zone.to_string();
                app.lookup_owned_fields.push(Field::WorkedCqZone);
            }
        }
        if app.form.worked_dxcc.is_empty() && !app.lookup_manual_fields.contains(&Field::WorkedDxcc)
        {
            if let Some(dxcc) = info.dxcc {
                app.form.worked_dxcc = dxcc.to_string();
                app.lookup_owned_fields.push(Field::WorkedDxcc);
            }
        }
    }
    app.lookup_result = result;
}

/// Handle a key event in the current view.
fn handle_key_with_channel(
    app: &mut App,
    key: crossterm::event::KeyEvent,
    channel: &tonic::transport::Channel,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    lookup_tx: &crate::events::LookupSender,
    rig_enabled_tx: &watch::Sender<bool>,
) {
    let field = app.form.focused;
    let manual_edit = matches!(app.view, app::View::LogEntry | app::View::Advanced)
        && !app.terminal_too_small
        && !app.trash.open
        && !app.portable.is_open()
        && app.extra_fields_editor.is_none()
        && app.reconciliation.is_none()
        && app.conflict_review.is_none()
        && app.pending_load.is_none()
        && !app.pending_rejected_load
        && !app.pending_rejected_discard
        && (matches!(
            key.code,
            crossterm::event::KeyCode::Backspace | crossterm::event::KeyCode::Delete
        ) || matches!(
            key.code,
            crossterm::event::KeyCode::Char('h' | 'H' | 'u' | 'U')
        ) && key
            .modifiers
            .contains(crossterm::event::KeyModifiers::CONTROL)
            || matches!(key.code, crossterm::event::KeyCode::Char(_))
                && !key
                    .modifiers
                    .contains(crossterm::event::KeyModifiers::CONTROL))
        && !key.modifiers.contains(crossterm::event::KeyModifiers::ALT)
        && !app.qso_list_focused
        && !app.search_focused;
    let old_callsign = app.form.callsign.clone();
    let old_session = app.draft_session;
    let old_editing_id = app.editing_local_id.clone();
    let old_report = if manual_edit && old_editing_id.is_none() {
        match field {
            Field::RstSent => Some(app.form.rst_sent.clone()),
            Field::RstRcvd => Some(app.form.rst_rcvd.clone()),
            _ => None,
        }
    } else {
        None
    };
    let replacing_selection = app.form.field_selected
        && matches!(key.code, crossterm::event::KeyCode::Char(_))
        && !key
            .modifiers
            .contains(crossterm::event::KeyModifiers::CONTROL);
    let before =
        (app.pending_save.is_some() || !app.unresolved_draft_generations.is_empty()).then(|| {
            (
                app.form.clone(),
                app.editing_local_id.clone(),
                app.qso_timer_active,
                app.qso_started_at,
            )
        });
    handle_key_inner(app, key, channel, event_tx, lookup_tx, rig_enabled_tx);
    portable::protect_worked_grid(app);
    if let Some(old_report) = old_report {
        match field {
            Field::RstSent if app.form.rst_sent != old_report || replacing_selection => {
                app.form.report_ownership.sent = true;
            }
            Field::RstRcvd if app.form.rst_rcvd != old_report || replacing_selection => {
                app.form.report_ownership.received = true;
            }
            _ => {}
        }
    }
    if manual_edit
        && matches!(
            field,
            Field::Qth
                | Field::WorkedName
                | Field::WorkedGrid
                | Field::WorkedCountry
                | Field::WorkedCqZone
                | Field::WorkedDxcc
        )
    {
        app.lookup_owned_fields.retain(|owned| *owned != field);
        if !app.lookup_manual_fields.contains(&field) {
            app.lookup_manual_fields.push(field);
        }
    }
    if !app.form.callsign.eq_ignore_ascii_case(&old_callsign)
        && app.editing_local_id == old_editing_id
        && app.draft_session == old_session
    {
        clear_lookup_owned_fields(app);
        app.lookup_manual_fields.clear();
        request_lookup(app, lookup_tx);
    }
    if let Some((form, editing_id, timer_active, started_at)) = before {
        if !app.form.has_same_values(&form)
            || app.editing_local_id != editing_id
            || app.qso_timer_active != timer_active
            || app.qso_started_at != started_at
        {
            app.draft_generation = app.draft_generation.wrapping_add(1);
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "top-level key dispatch; splitting would obscure the routing logic"
)]
fn handle_key_inner(
    app: &mut App,
    key: crossterm::event::KeyEvent,
    channel: &tonic::transport::Channel,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    lookup_tx: &crate::events::LookupSender,
    rig_enabled_tx: &watch::Sender<bool>,
) {
    use crossterm::event::{KeyCode, KeyModifiers};

    // Ctrl+Q quits from any state.
    if matches!(key.code, KeyCode::Char('q' | 'Q')) && key.modifiers.contains(KeyModifiers::CONTROL)
    {
        app.running = false;
        return;
    }

    if app.terminal_too_small {
        return;
    }

    if let Some(state) = &mut app.reconciliation {
        let session = state.session;
        let identity = state.logbook_id.clone();
        match state.key(key) {
            reconciliation::Action::None => {}
            reconciliation::Action::Close => app.reconciliation = None,
            reconciliation::Action::Refresh => {
                spawn_upload_list(session, identity, event_tx, channel);
            }
            reconciliation::Action::Resolve(request) => {
                let tx = event_tx.clone();
                let channel = channel.clone();
                tokio::spawn(async move {
                    let result = grpc::resolve_unresolved_upload(channel, request).await;
                    let _ = tx.send(AppEvent::UploadResolved { session, result });
                });
            }
        }
        return;
    }

    if app.conflict_review.is_some() {
        handle_conflict_key(app, key, channel, event_tx);
        return;
    }
    if app.trash.open {
        app.trash.handle_key(key, event_tx, channel);
        return;
    }
    if app.portable.is_open() {
        portable::handle(
            app,
            key,
            portable::Remote {
                channel,
                events: event_tx,
            },
        );
        return;
    }
    if app.pending_load.is_some() {
        match key.code {
            KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                if let Some((id, advanced)) = app.pending_load.take() {
                    load_qso_into_form(app, &id, lookup_tx);
                    if advanced {
                        switch_to_tab(app, AdvancedTab::Core);
                    }
                }
            }
            KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                app.pending_load = None;
                app.set_status("Draft retained");
            }
            _ => {}
        }
        return;
    }
    if app.pending_rejected_load {
        match key.code {
            KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                app.pending_rejected_load = false;
                restore_rejected_create(app, lookup_tx);
            }
            KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                app.pending_rejected_load = false;
                app.set_status("Draft retained");
            }
            _ => {}
        }
        return;
    }
    if app.pending_rejected_discard {
        match key.code {
            KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                app.pending_rejected_discard = false;
                discard_rejected_create(app);
            }
            KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                app.pending_rejected_discard = false;
                app.set_status("Rejected draft retained");
            }
            _ => {}
        }
        return;
    }

    if let Some(editor) = &mut app.extra_fields_editor {
        let rows_before = editor.rows.clone();
        let action = editor.handle_key(key);
        if (app.pending_save.is_some()
            || app.pending_create.is_some()
            || !app.unresolved_draft_generations.is_empty())
            && editor.rows != rows_before
        {
            app.draft_generation = app.draft_generation.wrapping_add(1);
        }
        match action {
            extra_fields::EditorAction::Continue => {}
            extra_fields::EditorAction::Cancel => app.extra_fields_editor = None,
            extra_fields::EditorAction::Save(rows) => {
                app.form.extra_fields = format!("{} field(s) - Enter to edit", rows.len());
                app.form.extra_field_rows = Some(rows);
                app.extra_fields_editor = None;
            }
        }
        return;
    }

    if matches!(app.view, app::View::ConfirmDeleteQso) {
        handle_confirm_delete_key(app, key, event_tx, channel);
        return;
    }
    if matches!(app.view, app::View::Help) && matches!(key.code, KeyCode::F(9 | 11 | 12)) {
        return;
    }

    if key.modifiers == KeyModifiers::CONTROL && !matches!(app.view, app::View::Help) {
        match key.code {
            KeyCode::Char('p' | 'P' | 'o' | 'O') => {
                portable::handle(
                    app,
                    key,
                    portable::Remote {
                        channel,
                        events: event_tx,
                    },
                );
                return;
            }
            KeyCode::Char('g' | 'G') => {
                portable::focus_worked(app);
                return;
            }
            _ => {}
        }
    }

    if matches!(key.code, KeyCode::F(11)) {
        app.reconciliation_session = app.reconciliation_session.wrapping_add(1);
        let session = app.reconciliation_session;
        app.reconciliation = Some(reconciliation::Reconciliation::new(session));
        spawn_upload_list(session, None, event_tx, channel);
        return;
    }

    if matches!(key.code, KeyCode::F(12)) {
        if app.pending_create.is_some() || app.pending_save.is_some() {
            app.set_error("A QSO save is already in progress");
        } else if app.rejected_creates.is_empty() {
            app.set_status("No rejected draft to discard");
        } else {
            app.pending_rejected_discard = true;
        }
        return;
    }

    if matches!(key.code, KeyCode::F(9)) {
        if app.pending_create.is_some() || app.pending_save.is_some() {
            app.set_error("A QSO save is already in progress");
        } else if app.unresolved_creates.is_empty() && !app.rejected_creates.is_empty() {
            if has_unsaved_draft(app) {
                app.pending_rejected_load = true;
            } else {
                restore_rejected_create(app, lookup_tx);
            }
        } else {
            retry_create(app, event_tx, channel);
        }
        return;
    }

    // F8 toggles rig control from any state.
    if matches!(key.code, KeyCode::F(8)) {
        app.toggle_rig_control();
        let _ = rig_enabled_tx.send(app.rig_control_enabled);
        if app.rig_control_enabled {
            app.set_status("Rig control enabled");
        } else {
            app.set_status("Rig control disabled");
        }
        return;
    }

    if matches!(app.view, app::View::Help) {
        match key.code {
            KeyCode::Up => app.help_scroll = app.help_scroll.saturating_sub(1),
            KeyCode::Down => {
                app.help_scroll = app
                    .help_scroll
                    .saturating_add(1)
                    .min(ui::help_max_scroll(app.terminal_height));
            }
            KeyCode::PageUp => app.help_scroll = app.help_scroll.saturating_sub(10),
            KeyCode::PageDown => {
                app.help_scroll = app
                    .help_scroll
                    .saturating_add(10)
                    .min(ui::help_max_scroll(app.terminal_height));
            }
            KeyCode::Esc | KeyCode::F(1) => {
                app.view = if app.help_return_advanced {
                    app::View::Advanced
                } else {
                    app::View::LogEntry
                };
            }
            _ => {}
        }
        return;
    }

    if key.code == KeyCode::F(1) {
        app.help_return_advanced = matches!(app.view, app::View::Advanced);
        app.help_scroll = 0;
        app.view = app::View::Help;
        return;
    }

    if trash::toggle(key) {
        app.trash.open = true;
        app.trash.refresh(event_tx, channel);
        return;
    }

    if app.search_focused {
        handle_search_key(app, key);
        return;
    }

    if app.qso_list_focused && matches!(key.code, KeyCode::F(4)) {
        app.qso_list_focused = false;
        app.qso_selected = None;
    }

    if app.qso_list_focused {
        handle_qso_list_key(app, key, lookup_tx);
        return;
    }

    if key.modifiers == KeyModifiers::CONTROL && matches!(key.code, KeyCode::Char('l' | 'L')) {
        if app.form.callsign.trim().len() < 3 {
            app.set_error("Enter at least three callsign characters");
        } else if !app.lookup_pending {
            request_lookup(app, lookup_tx);
        }
        return;
    }

    if matches!(app.view, app::View::Advanced)
        && is_engine_owned_field(app.form.focused)
        && (matches!(key.code, KeyCode::Backspace | KeyCode::Delete)
            || matches!(key.code, KeyCode::Char(_)) && !key.modifiers.contains(KeyModifiers::ALT))
    {
        app.set_error("This field is managed by the engine");
        return;
    }

    match key.code {
        KeyCode::Tab
            if matches!(app.view, app::View::Advanced)
                && key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            app.form.next_advanced_tab();
        }
        KeyCode::BackTab
            if matches!(app.view, app::View::Advanced)
                && key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            app.form.prev_advanced_tab();
        }
        KeyCode::Tab => match app.view {
            app::View::Advanced => app.form.next_advanced_field(),
            _ => app.form.next_field(),
        },
        KeyCode::BackTab => match app.view {
            app::View::Advanced => app.form.prev_advanced_field(),
            _ => app.form.prev_field(),
        },
        KeyCode::F(2) => match app.view {
            app::View::Advanced => {
                app.view = app::View::LogEntry;
                app.form.focused = Field::Callsign;
                app.form.field_selected = false;
            }
            app::View::LogEntry => {
                app.view = app::View::Advanced;
                app.form.advanced_tab = AdvancedTab::Core;
                app.form.focused = Field::Callsign;
                app.form.field_selected = true;
            }
            app::View::Help | app::View::ConfirmDeleteQso => {}
        },
        KeyCode::F(3) if matches!(app.view, app::View::LogEntry) => {
            if app.filtered_qsos().is_empty() {
                app.set_status("Refreshing QSOs");
                refresh_recent_qsos(app, event_tx, channel);
            } else {
                app.qso_list_focused = true;
                app.qso_selected = Some(0);
            }
        }
        KeyCode::F(4) if matches!(app.view, app::View::LogEntry) => {
            app.search_focused = true;
            app.search_cursor = app.search_text.chars().count();
            app.qso_list_focused = false;
        }
        KeyCode::F(5) if matches!(app.view, app::View::Advanced) => {
            app.form.next_advanced_tab();
        }
        KeyCode::F(6) if matches!(app.view, app::View::Advanced) => {
            app.form.prev_advanced_tab();
        }
        KeyCode::F(7) => {
            app.acknowledge_qso_start();
            app.set_status(format!("QSO timer started at {}", app.form.time));
        }
        KeyCode::F(10) => spawn_log_qso(app, event_tx, channel),
        KeyCode::Enter if key.modifiers.contains(KeyModifiers::ALT) => {
            spawn_log_qso(app, event_tx, channel);
        }
        KeyCode::Enter
            if matches!(app.view, app::View::Advanced)
                && app.form.focused == Field::ExtraFields =>
        {
            let original = app
                .editing_source_record
                .as_ref()
                .map(|qso| &qso.extra_fields);
            match grpc::extra_fields_from_form(&app.form, original) {
                Ok(fields) => {
                    app.extra_fields_editor = Some(extra_fields::ExtraFieldsEditor::new(&fields));
                }
                Err(error) => app.set_error(error.to_string()),
            }
        }
        KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete
            if matches!(app.view, app::View::Advanced)
                && app.form.focused == Field::ExtraFields
                && !key.modifiers.contains(KeyModifiers::ALT) => {}
        KeyCode::Home => app.form.move_cursor_home(),
        KeyCode::End => app.form.move_cursor_end(),
        KeyCode::Esc => match app.view {
            app::View::Advanced => {
                app.view = app::View::LogEntry;
                app.form.focused = Field::Callsign;
                app.form.field_selected = false;
            }
            app::View::LogEntry => {
                app.draft_generation = app.draft_generation.wrapping_add(1);
                app.draft_session = app.draft_session.wrapping_add(1);
                app.form = LogForm::new();
                app.last_rig_split = None;
                app.last_auto_rig_tx_power = None;
                cancel_lookup(app, lookup_tx);
                app.lookup_owned_fields.clear();
                app.lookup_manual_fields.clear();
                app.editing_local_id = None;
                app.editing_initial_form = None;
                app.editing_source_record = None;
                app.reset_timer();
            }
            app::View::Help | app::View::ConfirmDeleteQso => {}
        },
        KeyCode::Char('a' | 'A') if key.modifiers == KeyModifiers::CONTROL => {
            app.form.field_selected = app.form.focused_text_len() > 0;
        }
        KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('h' | 'H' | 'u' | 'U')
            if key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            app.form.clear_focused_text_field();
        }
        KeyCode::Left if app.form.is_cycle_field() => cycle_left(app),
        KeyCode::Right if app.form.is_cycle_field() => cycle_right(app),
        KeyCode::Left => app.form.move_cursor_left(),
        KeyCode::Right => app.form.move_cursor_right(),
        KeyCode::Backspace => app.form.backspace_at_cursor(),
        KeyCode::Delete => app.form.delete_at_cursor(),
        KeyCode::Char(_) if key.modifiers.contains(KeyModifiers::CONTROL) => {}
        KeyCode::Char(c) if key.modifiers.contains(KeyModifiers::ALT) => {
            jump_to_field(app, c);
        }
        KeyCode::Char(c) => handle_char_key(app, c),
        _ => {}
    }
}

fn is_engine_owned_field(field: Field) -> bool {
    matches!(
        field,
        Field::StationCallsign
            | Field::LotwSent
            | Field::LotwReceived
            | Field::QrzLogId
            | Field::QrzBookId
            | Field::SnapshotProfileName
            | Field::SnapshotStationCallsign
            | Field::SnapshotOperatorCallsign
            | Field::SnapshotOperatorName
            | Field::SnapshotGrid
            | Field::SnapshotCountry
            | Field::SnapshotState
            | Field::SnapshotCounty
            | Field::SnapshotArrlSection
            | Field::SnapshotDxcc
            | Field::SnapshotCqZone
            | Field::SnapshotItuZone
            | Field::SnapshotLatitude
            | Field::SnapshotLongitude
    )
}

fn cancel_lookup(app: &mut App, lookup_tx: &events::LookupSender) {
    app.lookup_generation = app.lookup_generation.wrapping_add(1);
    app.lookup_pending = false;
    app.lookup_result = None;
    lookup_tx.send_if_modified(|target| target.take().is_some());
}

fn request_lookup(app: &mut App, lookup_tx: &events::LookupSender) {
    if app.form.callsign.trim().len() < 3 {
        cancel_lookup(app, lookup_tx);
        return;
    }
    app.lookup_generation = app.lookup_generation.wrapping_add(1);
    app.lookup_result = None;
    let target = events::LookupTarget {
        callsign: app.form.callsign.trim().to_string(),
        generation: app.lookup_generation,
    };
    app.lookup_pending = lookup_tx.send(Some(target)).is_ok();
    if !app.lookup_pending {
        app.set_error("Callsign lookup unavailable");
    }
}

#[cfg(test)]
fn handle_key(
    app: &mut App,
    key: crossterm::event::KeyEvent,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    lookup_tx: &crate::events::LookupSender,
    rig_enabled_tx: &watch::Sender<bool>,
    endpoint: &str,
) {
    let endpoint = if endpoint.is_empty() {
        DEFAULT_RUST_ENDPOINT
    } else {
        endpoint
    };
    let Ok(channel) = grpc::create_channel(endpoint) else {
        return;
    };
    handle_key_with_channel(app, key, &channel, event_tx, lookup_tx, rig_enabled_tx);
}

/// Handle keyboard input while the search box is focused.
fn handle_search_key(app: &mut App, key: crossterm::event::KeyEvent) {
    use crossterm::event::{KeyCode, KeyModifiers};
    match key.code {
        KeyCode::Esc => {
            app.search_text.clear();
            app.search_cursor = 0;
            app.search_focused = false;
            app.qso_selected = None;
        }
        KeyCode::Backspace => {
            if app.search_cursor > 0 {
                let end = search_byte_index(&app.search_text, app.search_cursor);
                let start = search_byte_index(&app.search_text, app.search_cursor - 1);
                app.search_text.replace_range(start..end, "");
                app.search_cursor -= 1;
            }
            app.qso_selected = None;
        }
        KeyCode::Delete => {
            let start = search_byte_index(&app.search_text, app.search_cursor);
            let end = search_byte_index(&app.search_text, app.search_cursor.saturating_add(1));
            app.search_text.replace_range(start..end, "");
            app.qso_selected = None;
        }
        KeyCode::Left => app.search_cursor = app.search_cursor.saturating_sub(1),
        KeyCode::Right => {
            app.search_cursor = app
                .search_cursor
                .saturating_add(1)
                .min(app.search_text.chars().count());
        }
        KeyCode::Home => app.search_cursor = 0,
        KeyCode::End => app.search_cursor = app.search_text.chars().count(),
        KeyCode::Down | KeyCode::Enter | KeyCode::F(3) => {
            app.search_focused = false;
            let has_results = !app.filtered_qsos().is_empty();
            if has_results {
                app.qso_list_focused = true;
                app.qso_selected = Some(0);
            }
        }
        KeyCode::Tab => {
            app.search_focused = false;
        }
        KeyCode::Char(c)
            if !key.modifiers.contains(KeyModifiers::CONTROL)
                && !key.modifiers.contains(KeyModifiers::ALT) =>
        {
            let byte = search_byte_index(&app.search_text, app.search_cursor);
            app.search_text.insert(byte, c);
            app.search_cursor += 1;
            app.qso_selected = None;
        }
        _ => {}
    }
}

fn search_byte_index(text: &str, cursor: usize) -> usize {
    text.char_indices()
        .nth(cursor)
        .map_or(text.len(), |(offset, _)| offset)
}

/// Navigate the QSO list with keyboard (active when `app.qso_list_focused` is true).
fn handle_qso_list_key(
    app: &mut App,
    key: crossterm::event::KeyEvent,
    lookup_tx: &crate::events::LookupSender,
) {
    use crossterm::event::KeyCode;
    let (max, selected_id) = {
        let filtered = app.filtered_qsos();
        let max = filtered.len().saturating_sub(1);
        let selected_id = app
            .qso_selected
            .and_then(|i| filtered.get(i).map(|q| q.local_id.clone()));
        (max, selected_id)
    };
    match key.code {
        KeyCode::Up => {
            app.qso_selected = Some(match app.qso_selected {
                Some(i) if i > 0 => i - 1,
                _ => 0,
            });
        }
        KeyCode::Down => {
            app.qso_selected = Some(match app.qso_selected {
                Some(i) => (i + 1).min(max),
                None => 0,
            });
        }
        KeyCode::Home
            if key
                .modifiers
                .contains(crossterm::event::KeyModifiers::CONTROL) =>
        {
            app.qso_selected = Some(0);
        }
        KeyCode::End
            if key
                .modifiers
                .contains(crossterm::event::KeyModifiers::CONTROL) =>
        {
            app.qso_selected = Some(max);
        }
        KeyCode::Enter => {
            if let Some(id) = selected_id {
                request_qso_load(app, id, false, lookup_tx);
            } else {
                app.qso_list_focused = false;
            }
        }
        KeyCode::F(2) => {
            if let Some(id) = selected_id {
                request_qso_load(app, id, true, lookup_tx);
            } else {
                app.qso_list_focused = false;
            }
        }
        KeyCode::Char('d' | 'D') | KeyCode::Delete
            if !key.modifiers.intersects(
                crossterm::event::KeyModifiers::CONTROL | crossterm::event::KeyModifiers::ALT,
            ) =>
        {
            if let Some(id) = selected_id {
                app.delete_candidate_id = Some(id);
                app.view = app::View::ConfirmDeleteQso;
            }
        }
        KeyCode::Char('p' | 'P') => {
            app.set_status("Open Trash with Ctrl+T to review a purge");
        }
        KeyCode::Esc | KeyCode::F(3) => {
            app.qso_list_focused = false;
            app.qso_selected = None;
        }
        _ => {}
    }
}

/// Handle key input while the delete-confirmation dialog is showing.
fn handle_confirm_delete_key(
    app: &mut App,
    key: crossterm::event::KeyEvent,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    channel: &tonic::transport::Channel,
) {
    use crossterm::event::{KeyCode, KeyModifiers};
    if app.delete_inflight
        || key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return;
    }
    match key.code {
        KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
            if let Some(id) = app.delete_candidate_id.as_deref() {
                app.delete_inflight = true;
                spawn_delete_qso(id, event_tx, channel);
            }
        }
        KeyCode::Char('n' | 'N') | KeyCode::Esc => {
            app.delete_candidate_id = None;
            app.view = app::View::LogEntry;
        }
        _ => {}
    }
}

/// Spawn a task to delete a QSO by its local ID and forward the result to the event channel.
fn spawn_delete_qso(
    local_id: &str,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    channel: &tonic::transport::Channel,
) {
    let tx = event_tx.clone();
    let channel = channel.clone();
    let id = local_id.to_string();
    tokio::spawn(async move {
        let result = if grpc::delete_qso(channel, &id).await.is_ok() {
            AppEvent::QsoDeleted(id)
        } else {
            AppEvent::QsoDeleteFailed
        };
        let _ = tx.send(result);
    });
}

/// Handle a plain character key press — type-selects Band/Mode, or appends to text fields.
fn handle_char_key(app: &mut App, c: char) {
    let focused = app.form.focused;
    if focused == Field::Callsign
        && (app.form.callsign.is_empty() || app.form.field_selected)
        && app.editing_local_id.is_none()
        && !app.qso_timer_active
    {
        app.form.refresh_automatic_timestamp();
    }
    match focused {
        Field::Band => app.form.type_select_band(c),
        Field::Mode => app.form.type_select_mode(c),
        _ => {
            let ch = if matches!(
                focused,
                Field::Callsign
                    | Field::WorkedSites
                    | Field::LocalSites
                    | Field::StationCallsign
                    | Field::WorkedOperatorCallsign
                    | Field::SnapshotStationCallsign
                    | Field::SnapshotOperatorCallsign
            ) {
                c.to_ascii_uppercase()
            } else {
                c
            };
            app.form.insert_char_at_cursor(ch);
        }
    }
}

fn digit_to_tab(ch: char) -> Option<AdvancedTab> {
    match ch {
        '1' => Some(AdvancedTab::Core),
        '2' => Some(AdvancedTab::Lookup),
        '3' => Some(AdvancedTab::Qsl),
        '4' => Some(AdvancedTab::Contest),
        '5' => Some(AdvancedTab::Station),
        '6' => Some(AdvancedTab::Transcript),
        '7' => Some(AdvancedTab::Metadata),
        _ => None,
    }
}

fn switch_to_tab(app: &mut App, tab: AdvancedTab) {
    app.view = app::View::Advanced;
    app.form.advanced_tab = tab;
    app.form.focused = tab.first_field();
    app.form.field_selected = true;
    app.form.field_cursor = app.form.focused_text_len();
    app.qso_list_focused = false;
}

/// Jump form focus to the field bound to `ch` (Alt+key mapping).
fn jump_to_field(app: &mut App, ch: char) {
    if let Some(tab) = digit_to_tab(ch) {
        switch_to_tab(app, tab);
        return;
    }
    if matches!(app.view, app::View::Advanced)
        && app.form.advanced_tab == AdvancedTab::Metadata
        && ch.eq_ignore_ascii_case(&'e')
    {
        app.form.focused = Field::ExtraFields;
        app.form.field_selected = false;
        app.qso_list_focused = false;
        return;
    }
    if matches!(app.view, app::View::Advanced) && app.form.advanced_tab == AdvancedTab::Contest {
        match ch.to_ascii_lowercase() {
            'o' => {
                app.form.focused = Field::ExchangeSent;
                app.form.field_selected = true;
                app.qso_list_focused = false;
                return;
            }
            'n' => {
                app.form.focused = Field::ExchangeRcvd;
                app.form.field_selected = true;
                app.qso_list_focused = false;
                return;
            }
            _ => {}
        }
    }
    let (target, mut tab) = match ch.to_ascii_lowercase() {
        'c' => (Field::Callsign, None),
        'b' => (Field::Band, None),
        'm' => (Field::Mode, None),
        's' => (Field::RstSent, None),
        'r' => (Field::RstRcvd, None),
        'o' => (Field::Comment, None),
        'n' => (Field::Notes, None),
        'f' => (Field::FrequencyMhz, None),
        'd' => (Field::Date, None),
        't' => (Field::Time, None),
        'e' => (Field::TimeOff, None),
        'q' => (Field::Qth, None),
        'a' => (Field::WorkedName, Some(AdvancedTab::Lookup)),
        'k' => (Field::Skcc, Some(AdvancedTab::Lookup)),
        'w' => (Field::TxPower, Some(AdvancedTab::Core)),
        'p' => (Field::PropMode, Some(AdvancedTab::Contest)),
        'u' => (Field::Submode, Some(AdvancedTab::Core)),
        'l' => (Field::WorkedGrid, Some(AdvancedTab::Lookup)),
        'v' => (Field::WorkedContinent, Some(AdvancedTab::Lookup)),
        'i' => (Field::Iota, Some(AdvancedTab::Lookup)),
        'h' => (Field::WorkedState, Some(AdvancedTab::Lookup)),
        'y' => (Field::WorkedCounty, Some(AdvancedTab::Lookup)),
        'x' => (Field::ArrlSection, Some(AdvancedTab::Lookup)),
        'g' => (Field::ContestId, Some(AdvancedTab::Contest)),
        'j' => (Field::SerialSent, Some(AdvancedTab::Contest)),
        'z' => (Field::SerialRcvd, Some(AdvancedTab::Contest)),
        _ => return,
    };
    if tab.is_none() && matches!(app.view, app::View::Advanced) {
        tab = Some(advanced_tab_for_field(target));
    }
    if let Some(tab) = tab {
        switch_to_tab(app, tab);
    }
    app.form.focused = target;
    app.form.field_selected = true;
    app.form.field_cursor = app.form.focused_text_len();
    app.qso_list_focused = false;
}

fn advanced_tab_for_field(field: Field) -> AdvancedTab {
    match field {
        Field::Callsign
        | Field::Band
        | Field::Mode
        | Field::FrequencyMhz
        | Field::Date
        | Field::Time
        | Field::TimeOff
        | Field::StationCallsign
        | Field::RstSent
        | Field::RstRcvd
        | Field::TxPower
        | Field::Submode
        | Field::Comment
        | Field::Notes
        | Field::WorkedSites
        | Field::LocalSites
        | Field::CwDecodeRxWpm => AdvancedTab::Core,
        Field::WorkedOperatorCallsign
        | Field::WorkedName
        | Field::WorkedGrid
        | Field::WorkedCountry
        | Field::WorkedDxcc
        | Field::WorkedState
        | Field::WorkedCqZone
        | Field::WorkedItuZone
        | Field::WorkedCounty
        | Field::Iota
        | Field::WorkedContinent
        | Field::ArrlSection
        | Field::Skcc => AdvancedTab::Lookup,
        Field::ContestId
        | Field::SerialSent
        | Field::SerialRcvd
        | Field::ExchangeSent
        | Field::ExchangeRcvd
        | Field::PropMode
        | Field::SatName
        | Field::SatMode => AdvancedTab::Contest,
        Field::QslSentStatus
        | Field::QslSentDate
        | Field::QslReceivedStatus
        | Field::QslReceivedDate
        | Field::LotwSent
        | Field::LotwReceived
        | Field::EqslSent
        | Field::EqslReceived
        | Field::QrzLogId
        | Field::QrzBookId => AdvancedTab::Qsl,
        Field::Qth
        | Field::SnapshotProfileName
        | Field::SnapshotStationCallsign
        | Field::SnapshotOperatorCallsign
        | Field::SnapshotOperatorName
        | Field::SnapshotGrid
        | Field::SnapshotCountry
        | Field::SnapshotState
        | Field::SnapshotCounty
        | Field::SnapshotArrlSection
        | Field::SnapshotDxcc
        | Field::SnapshotCqZone
        | Field::SnapshotItuZone
        | Field::SnapshotLatitude
        | Field::SnapshotLongitude => AdvancedTab::Station,
        Field::CwDecodeTranscript => AdvancedTab::Transcript,
        Field::LocalId
        | Field::SyncStatus
        | Field::CreatedAt
        | Field::UpdatedAt
        | Field::ExtraFields => AdvancedTab::Metadata,
    }
}

fn sync_status_label(status: i32) -> &'static str {
    use qsoripper_core::proto::qsoripper::domain::SyncStatus;

    match SyncStatus::try_from(status).ok() {
        Some(SyncStatus::LocalOnly) => "Local only",
        Some(SyncStatus::Synced) => "Synced",
        Some(SyncStatus::Modified) => "Modified",
        Some(SyncStatus::Conflict) => "Conflict",
        _ => "Unspecified",
    }
}

fn request_qso_load(
    app: &mut App,
    id: String,
    advanced: bool,
    lookup_tx: &crate::events::LookupSender,
) {
    if has_unsaved_draft(app) {
        app.pending_load = Some((id, advanced));
    } else {
        load_qso_into_form(app, &id, lookup_tx);
        if advanced {
            switch_to_tab(app, AdvancedTab::Core);
        }
    }
}

fn has_unsaved_draft(app: &App) -> bool {
    if app.qso_timer_active || app.pending_save.is_some() {
        return true;
    }
    if let Some(initial) = &app.editing_initial_form {
        return !app.form.has_same_values(initial);
    }
    let mut blank = LogForm::new();
    blank.band_idx = app.form.band_idx;
    blank.mode_idx = app.form.mode_idx;
    blank.frequency_mhz.clone_from(&app.form.frequency_mhz);
    blank.rig_frequency_rx_hz = app.form.rig_frequency_rx_hz;
    blank.rig_band_rx.clone_from(&app.form.rig_band_rx);
    if app.form.timestamp_automatic {
        blank.date.clone_from(&app.form.date);
        blank.time.clone_from(&app.form.time);
    }
    if !app.form.report_ownership.sent {
        blank.rst_sent.clone_from(&app.form.rst_sent);
    }
    if !app.form.report_ownership.received {
        blank.rst_rcvd.clone_from(&app.form.rst_rcvd);
    }
    if app.last_auto_rig_tx_power.as_ref() == Some(&app.form.tx_power) {
        blank.tx_power.clone_from(&app.form.tx_power);
    }
    !app.form.has_same_values(&blank)
}

/// Load the complete QSO into the edit form.
fn load_qso_into_form(app: &mut App, local_id: &str, lookup_tx: &crate::events::LookupSender) {
    let Some(qso) = app
        .recent_qsos
        .iter()
        .find(|q| q.local_id == local_id)
        .cloned()
    else {
        return;
    };

    load_record_into_form(app, &qso, local_id, lookup_tx);
}

#[expect(
    clippy::too_many_lines,
    reason = "loading a QSO maps its visible fields"
)]
fn load_record_into_form(
    app: &mut App,
    qso: &app::RecentQso,
    local_id: &str,
    lookup_tx: &crate::events::LookupSender,
) {
    let advanced_tab = app.form.advanced_tab;
    app.draft_generation = app.draft_generation.wrapping_add(1);
    app.draft_session = app.draft_session.wrapping_add(1);
    app.form = LogForm::new();
    app.last_rig_split = None;
    app.last_auto_rig_tx_power = None;
    app.form.advanced_tab = advanced_tab;

    app.form.callsign.clone_from(&qso.callsign);
    if let Some(bi) = BANDS.iter().position(|&b| b == qso.band.as_str()) {
        app.form.band_idx = bi;
    }
    if let Some(mi) = MODES.iter().position(|&m| m == qso.mode.as_str()) {
        app.form.mode_idx = mi;
    }
    app.form.on_band_change();
    app.form.frequency_mhz.clear();
    app.form.rst_sent.clone_from(&qso.rst_sent);
    app.form.rst_rcvd.clone_from(&qso.rst_rcvd);
    app.form.time.clone_from(&qso.utc);
    app.form.worked_name = qso
        .source_record
        .worked_operator_name
        .clone()
        .unwrap_or_default();

    let src = &qso.source_record;
    app.form.local_id.clone_from(&src.local_id);
    app.form.station_callsign.clone_from(&src.station_callsign);
    app.form.qsl_sent_status = grpc::format_qsl_status(src.qsl_sent_status);
    app.form.qsl_received_status = grpc::format_qsl_status(src.qsl_received_status);
    app.form.lotw_sent = grpc::format_optional_bool(src.lotw_sent);
    app.form.lotw_received = grpc::format_optional_bool(src.lotw_received);
    app.form.eqsl_sent = grpc::format_optional_bool(src.eqsl_sent);
    app.form.eqsl_received = grpc::format_optional_bool(src.eqsl_received);
    app.form.qsl_sent_date = grpc::format_optional_date(src.qsl_sent_date.as_ref());
    app.form.qsl_received_date = grpc::format_optional_date(src.qsl_received_date.as_ref());
    app.form.qrz_log_id = src.qrz_logid.clone().unwrap_or_default();
    app.form.qrz_book_id = src.qrz_bookid.clone().unwrap_or_default();
    app.form.sync_status = sync_status_label(src.sync_status).to_string();
    app.form.created_at = grpc::format_optional_timestamp(src.created_at.as_ref());
    app.form.updated_at = grpc::format_optional_timestamp(src.updated_at.as_ref());
    let editor = extra_fields::ExtraFieldsEditor::new(&src.extra_fields);
    app.form.extra_fields = format!("{} field(s) - Enter to edit", editor.rows.len());
    app.form.extra_field_rows = Some(editor.rows);
    app.form.comment = src.comment.clone().unwrap_or_default();
    app.form.notes = src.notes.clone().unwrap_or_default();
    app.form.worked_sites = portable::worked(src);
    app.form.local_sites = portable::local(src);
    if let Some(hz) = src.frequency_hz {
        app.form.frequency_mhz = grpc::format_frequency_mhz(hz);
    } else if let Some(khz) = {
        #[allow(deprecated)]
        {
            src.frequency_khz
        }
    } {
        app.form.frequency_mhz = grpc::format_frequency_mhz(khz * 1_000);
    }
    app.form.rig_frequency_rx_hz = src.frequency_rx_hz;
    app.form.rig_band_rx = qsoripper_core::proto::qsoripper::domain::Band::try_from(src.band_rx)
        .ok()
        .and_then(qsoripper_core::domain::band::band_to_adif)
        .map(str::to_string);
    if let Some(ref ts) = src.utc_timestamp {
        if let Some(dt) = qsoripper_core::utc::from_timestamp(ts) {
            app.form.date = qsoripper_core::utc::format_date(dt);
        }
    }
    app.form.timestamp_automatic = false;
    if let Some(ref ts) = src.utc_end_timestamp {
        if let Some(dt) = qsoripper_core::utc::from_timestamp(ts) {
            app.form.time_off = qsoripper_core::utc::format_minutes(dt);
        }
    }
    // qth is not stored on QsoRecord; it comes from the lookup result.
    app.form.tx_power = src.tx_power.clone().unwrap_or_default();
    app.form.submode_override = src.submode.clone().unwrap_or_default();
    app.form.contest_id = src.contest_id.clone().unwrap_or_default();
    app.form.serial_sent = src.serial_sent.clone().unwrap_or_default();
    app.form.serial_rcvd = src.serial_received.clone().unwrap_or_default();
    app.form.exchange_sent = src.exchange_sent.clone().unwrap_or_default();
    app.form.exchange_rcvd = src.exchange_received.clone().unwrap_or_default();
    app.form.prop_mode = src.prop_mode.clone().unwrap_or_default();
    app.form.sat_name = src.sat_name.clone().unwrap_or_default();
    app.form.sat_mode = src.sat_mode.clone().unwrap_or_default();
    app.form.iota = src.worked_iota.clone().unwrap_or_default();
    app.form.arrl_section = src.worked_arrl_section.clone().unwrap_or_default();
    app.form.worked_state = src.worked_state.clone().unwrap_or_default();
    app.form.worked_county = src.worked_county.clone().unwrap_or_default();
    app.form.worked_grid = src.worked_grid.clone().unwrap_or_default();
    app.form.worked_country = src.worked_country.clone().unwrap_or_default();
    app.form.worked_dxcc = src.worked_dxcc.map(|v| v.to_string()).unwrap_or_default();
    app.form.worked_cq_zone = src
        .worked_cq_zone
        .map(|v| v.to_string())
        .unwrap_or_default();
    app.form.worked_itu_zone = src
        .worked_itu_zone
        .map(|v| v.to_string())
        .unwrap_or_default();
    app.form.worked_continent = src.worked_continent.clone().unwrap_or_default();
    app.form.worked_operator_callsign = src.worked_operator_callsign.clone().unwrap_or_default();
    app.form.skcc = src.skcc.clone().unwrap_or_default();
    app.form.cw_decode_rx_wpm = src
        .cw_decode_rx_wpm
        .map(|value| value.to_string())
        .unwrap_or_default();
    app.form.cw_decode_transcript = src.cw_decode_transcript.clone().unwrap_or_default();
    app.form.snapshot_profile_name.clear();
    app.form.snapshot_station_callsign.clear();
    app.form.snapshot_operator_callsign.clear();
    app.form.snapshot_operator_name.clear();
    app.form.snapshot_grid.clear();
    app.form.snapshot_country.clear();
    app.form.snapshot_state.clear();
    app.form.snapshot_county.clear();
    app.form.snapshot_arrl_section.clear();
    app.form.snapshot_dxcc.clear();
    app.form.snapshot_cq_zone.clear();
    app.form.snapshot_itu_zone.clear();
    app.form.snapshot_latitude.clear();
    app.form.snapshot_longitude.clear();
    if let Some(snapshot) = src.station_snapshot.as_ref() {
        app.form.snapshot_profile_name = snapshot.profile_name.clone().unwrap_or_default();
        app.form
            .snapshot_station_callsign
            .clone_from(&snapshot.station_callsign);
        app.form.snapshot_operator_callsign =
            snapshot.operator_callsign.clone().unwrap_or_default();
        app.form.snapshot_operator_name = snapshot.operator_name.clone().unwrap_or_default();
        app.form.snapshot_grid = snapshot.grid.clone().unwrap_or_default();
        app.form.snapshot_country = snapshot.country.clone().unwrap_or_default();
        app.form.snapshot_state = snapshot.state.clone().unwrap_or_default();
        app.form.snapshot_county = snapshot.county.clone().unwrap_or_default();
        app.form.snapshot_arrl_section = snapshot.arrl_section.clone().unwrap_or_default();
        app.form.snapshot_dxcc = snapshot
            .dxcc
            .map(|value| value.to_string())
            .unwrap_or_default();
        app.form.snapshot_cq_zone = snapshot
            .cq_zone
            .map(|value| value.to_string())
            .unwrap_or_default();
        app.form.snapshot_itu_zone = snapshot
            .itu_zone
            .map(|value| value.to_string())
            .unwrap_or_default();
        app.form.snapshot_latitude = snapshot
            .latitude
            .map(|value| value.to_string())
            .unwrap_or_default();
        app.form.snapshot_longitude = snapshot
            .longitude
            .map(|value| value.to_string())
            .unwrap_or_default();
    }

    app.form.focused = Field::Callsign;
    app.form.field_selected = true;
    app.qso_list_focused = false;
    app.qso_selected = None;
    app.editing_local_id = Some(local_id.to_string());
    app.lookup_owned_fields.clear();
    app.lookup_manual_fields.clear();
    cancel_lookup(app, lookup_tx);
    app.editing_initial_form = Some(app.form.clone());
    app.editing_source_record = Some(qso.source_record.clone());
    if matches!(app.view, app::View::Advanced) {
        app.view = app::View::LogEntry;
    }
}

/// Spawn a task to save the current form contents.
///
/// If `editing_local_id` is set, calls `UpdateQso`; otherwise calls `LogQso`.
/// When editing, the original `source_record` is passed along so that `update_qso`
/// can preserve non-form fields (QSL status, metadata, extra ADIF overflow, etc.).
#[expect(
    clippy::too_many_lines,
    reason = "save routing keeps both update and create checks together"
)]
fn spawn_log_qso(
    app: &mut App,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    channel: &tonic::transport::Channel,
) {
    if app.pending_save.is_some() {
        app.set_error("A QSO save is already in progress");
        return;
    }
    if app.pending_create.is_some() {
        app.set_error("A QSO save is already in progress");
        return;
    }
    if app.is_saved_draft_call() {
        app.set_error("QSO already logged. Change the callsign or clear the basic form with Esc");
        return;
    }
    if app.editing_local_id.is_none()
        && app
            .unresolved_draft_generations
            .iter()
            .any(|(_, _, session)| *session == app.draft_session)
    {
        app.set_error("QSO save UNKNOWN. F9 retries it; Esc starts a new draft");
        return;
    }
    app.pending_save = Some((
        app.form.clone(),
        app.editing_local_id.clone(),
        app.draft_generation,
    ));
    app.create_notice = None;
    app.status_message = None;
    let tx = event_tx.clone();
    let channel = channel.clone();
    let form_snap = app.form.clone();
    let editing_id = app.editing_local_id.clone();
    let initial_form = app.editing_initial_form.clone();
    let timer_end =
        (editing_id.is_none() && app.qso_timer_active && form_snap.time_off.trim().is_empty())
            .then(time::OffsetDateTime::now_utc);
    let lookup_snap = None;

    // Capture the original QsoRecord for lossless round-trip during edits.
    let base_record = app.editing_source_record.clone();
    if editing_id.is_some() && (base_record.is_none() || initial_form.is_none()) {
        app.pending_save = None;
        app.set_error("The original QSO is unavailable; reload it before saving");
        return;
    }

    if let Some(local_id) = editing_id {
        tokio::spawn(async move {
            match Box::pin(grpc::update_qso(
                channel,
                &local_id,
                &form_snap,
                lookup_snap,
                base_record,
                initial_form.as_ref(),
            ))
            .await
            {
                Ok(grpc::MergeOutcome::Updated { submitted, stored }) => {
                    let _ = tx.send(AppEvent::QsoUpdateCommitted { submitted, stored });
                }
                Ok(grpc::MergeOutcome::Conflict {
                    base,
                    desired,
                    conflict,
                }) => {
                    let _ = tx.send(AppEvent::QsoUpdateConflict {
                        base,
                        desired,
                        conflict,
                    });
                }
                Err(e) => {
                    let event = if e.is::<grpc::UpdateOutcomeUnknown>() {
                        AppEvent::QsoUpdateUnknown
                    } else {
                        AppEvent::QsoUpdateFailed(e.to_string())
                    };
                    let _ = tx.send(event);
                }
            }
        });
        return;
    }
    if let Some(error) = &app.operation_storage_error {
        app.pending_save = None;
        app.set_error(format!("Cannot store pending QSO: {error}"));
        return;
    }
    let recovered = app
        .recovered_draft
        .as_ref()
        .filter(|(_, _, session)| *session == app.draft_session);
    let sync_to_qrz = recovered.is_some_and(|(request, _, _)| request.sync_to_qrz);
    let sync_to_lotw = recovered.is_some_and(|(request, _, _)| request.sync_to_lotw);
    let qso_result = if let Some((request, initial, _)) = recovered {
        request
            .qso
            .as_ref()
            .context("The recovered draft has no QSO")
            .and_then(|original| grpc::build_recovered_qso(&form_snap, original, initial))
    } else {
        grpc::build_new_qso(&form_snap, lookup_snap)
    };
    let mut qso = match qso_result {
        Ok(qso) => qso,
        Err(error) => {
            app.pending_save = None;
            app.set_error(format!("Log failed: {error}"));
            return;
        }
    };
    if let Some(end) = timer_end {
        if let Err(error) = apply_timer_end(&mut qso, end) {
            app.pending_save = None;
            app.set_error(error.to_string());
            return;
        }
    }
    if app.unresolved_creates.iter().any(|pending| {
        pending.qso.as_ref().is_some_and(|saved| {
            !saved.worked_callsign.is_empty()
                && saved
                    .worked_callsign
                    .eq_ignore_ascii_case(&qso.worked_callsign)
        })
    }) {
        app.pending_save = None;
        app.set_error("This QSO save is UNKNOWN. Press F9 to retry it");
        return;
    }
    app.pending_create = Some(safe_create::PendingCreate {
        request: qsoripper_core::proto::qsoripper::services::LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: String::new(),
            qso: Some(qso),
            sync_to_qrz,
            sync_to_lotw,
        },
        retry: false,
        draft_session: Some(app.draft_session),
    });
    spawn_create_identity(tx, channel);
}

fn apply_timer_end(
    qso: &mut qsoripper_core::proto::qsoripper::domain::QsoRecord,
    end: time::OffsetDateTime,
) -> anyhow::Result<()> {
    let timestamp = qsoripper_core::utc::to_timestamp(end);
    anyhow::ensure!(
        qso.utc_timestamp
            .as_ref()
            .is_some_and(|start| start.seconds <= timestamp.seconds),
        "QSO start time is after the current time"
    );
    qso.utc_end_timestamp = Some(timestamp);
    Ok(())
}

fn spawn_create_identity(tx: mpsc::UnboundedSender<AppEvent>, channel: tonic::transport::Channel) {
    tokio::spawn(async move {
        let result = grpc::logbook_identity(channel).await.map_err(|error| {
            if error.code() == tonic::Code::Unimplemented {
                "Engine does not support safe QSO saves".to_string()
            } else {
                "Cannot identify the logbook".to_string()
            }
        });
        let _ = tx.send(AppEvent::QsoCreateIdentity(result));
    });
}

fn retry_create(
    app: &mut App,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    channel: &tonic::transport::Channel,
) {
    if app.pending_create.is_some() || app.pending_save.is_some() {
        app.set_error("A QSO save is already in progress");
        return;
    }
    let Some(request) = app.unresolved_creates.first().cloned() else {
        app.set_status("No unknown QSO save to retry");
        return;
    };
    app.pending_create = Some(safe_create::PendingCreate {
        request,
        retry: true,
        draft_session: None,
    });
    app.status_message = None;
    spawn_create_identity(event_tx.clone(), channel.clone());
}

fn retain_unknown_create(app: &mut App, pending: safe_create::PendingCreate) {
    let operation_id = pending.request.operation_id.clone();
    if !app
        .unresolved_creates
        .iter()
        .any(|item| item.operation_id == operation_id)
    {
        app.unresolved_creates.push(pending.request);
    }
    if let Some((form, None, generation)) = app.pending_save.take() {
        if let Some(session) = pending.draft_session {
            app.unresolved_draft_generations
                .push((operation_id.clone(), generation, session));
            app.unresolved_draft_forms.push((operation_id, form));
        }
    }
    app.set_error("QSO save UNKNOWN. F9 retries the saved request");
}

fn handle_create_identity(
    app: &mut App,
    result: Result<String, String>,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    channel: &tonic::transport::Channel,
) {
    let Some(mut pending) = app.pending_create.take() else {
        return;
    };
    let identity = match result {
        Ok(id) if uuid::Uuid::parse_str(&id).is_ok() => id,
        _ => {
            app.pending_save = None;
            app.set_error("Cannot identify logbook or engine lacks safe saves");
            return;
        }
    };
    if pending.retry && pending.request.expected_logbook_id != identity {
        if app.unresolved_creates.len() > 1 {
            app.unresolved_creates.rotate_left(1);
        }
        app.set_error("Wrong logbook for saved QSO. Connect to its original logbook");
        return;
    }
    if !pending.retry {
        let recovered = app
            .recovered_draft
            .as_ref()
            .filter(|(_, _, session)| Some(*session) == pending.draft_session)
            .map(|(request, _, _)| request.clone());
        if recovered
            .as_ref()
            .is_some_and(|request| request.expected_logbook_id != identity)
        {
            app.pending_save = None;
            app.set_error("Connect to the original logbook before saving this draft");
            return;
        }
        pending.request.expected_logbook_id = identity;
        if safe_create::is_oversized(&pending.request) {
            app.pending_save = None;
            app.set_error("QSO too large. Shorten notes or extra fields");
            return;
        }
        let result = app
            .operation_dir
            .as_ref()
            .context("pending QSO directory unavailable")
            .and_then(|dir| safe_create::persist(dir, &pending.request));
        if result.is_err() {
            app.pending_save = None;
            app.operation_storage_error =
                Some("Cannot store pending QSO. Restart after checking storage".into());
            app.set_error("Cannot store pending QSO; save was not sent");
            return;
        }
        app.unresolved_creates.push(pending.request.clone());
        if let Some(original) = recovered {
            if app
                .rejected_dir
                .as_ref()
                .is_some_and(|dir| safe_create::remove(dir, &original).is_ok())
            {
                app.rejected_creates
                    .retain(|request| request.operation_id != original.operation_id);
                app.recovered_draft = None;
            }
        }
    }
    let request = pending.request.clone();
    app.pending_create = Some(pending);
    let tx = event_tx.clone();
    let channel = channel.clone();
    tokio::spawn(async move {
        match grpc::log_qso_once(channel, request).await {
            Ok(response) => {
                let _ = tx.send(AppEvent::QsoCreateCompleted(response));
            }
            Err(_) => {
                let _ = tx.send(AppEvent::QsoCreateUnknown);
            }
        }
    });
}

#[expect(
    clippy::too_many_lines,
    reason = "create response routing keeps recovery decisions together"
)]
fn handle_create_completed(
    app: &mut App,
    response: &qsoripper_core::proto::qsoripper::services::LogQsoOnceResponse,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    channel: &tonic::transport::Channel,
) {
    use qsoripper_core::proto::qsoripper::services::{
        LogQsoOnceDisposition, LogQsoOnceQsoState, LogQsoOnceSyncState,
    };
    let Some(pending) = app.pending_create.take() else {
        return;
    };
    if response.disposition == i32::from(LogQsoOnceDisposition::Rejected) {
        if response.local_id.is_empty()
            && response.qso_state == 0
            && response.qrz_sync_state == 0
            && response.lotw_sync_state == 0
            && response.qrz_logid.is_none()
            && response.qrz_sync_error.is_none()
            && response.lotw_sync_error.is_none()
        {
            handle_rejected_create(app, pending);
        } else {
            retain_unknown_create(app, pending);
        }
        return;
    }
    let state = LogQsoOnceQsoState::try_from(response.qso_state).ok();
    if !matches!(
        LogQsoOnceDisposition::try_from(response.disposition),
        Ok(LogQsoOnceDisposition::Inserted | LogQsoOnceDisposition::Replayed)
    ) || !matches!(
        state,
        Some(LogQsoOnceQsoState::Active | LogQsoOnceQsoState::Deleted | LogQsoOnceQsoState::Purged)
    ) || !is_canonical_uuid(&response.local_id)
        || !valid_sync_state(response.qrz_sync_state, pending.request.sync_to_qrz)
        || !valid_sync_state(response.lotw_sync_state, pending.request.sync_to_lotw)
    {
        retain_unknown_create(app, pending);
        return;
    }
    let removed = app
        .operation_dir
        .as_ref()
        .is_some_and(|dir| safe_create::remove(dir, &pending.request).is_ok());
    if !removed {
        retain_unknown_create(app, pending);
        app.set_error("QSO saved, but recovery file remains. F9 checks it again");
        return;
    }
    let original_draft = app
        .unresolved_draft_generations
        .iter()
        .find(|(id, _, _)| id == &pending.request.operation_id)
        .map(|(_, generation, session)| (*generation, *session))
        .or_else(|| {
            app.pending_save.as_ref().and_then(|(_, id, generation)| {
                id.is_none()
                    .then_some((*generation, pending.draft_session?))
            })
        });
    let matches_unknown_draft = original_draft.is_some_and(|(generation, session)| {
        app.editing_local_id.is_none()
            && generation == app.draft_generation
            && session == app.draft_session
    });
    let modified_saved_draft = original_draft.is_some_and(|(generation, session)| {
        app.editing_local_id.is_none()
            && generation != app.draft_generation
            && session == app.draft_session
    });
    app.unresolved_creates
        .retain(|request| request.operation_id != pending.request.operation_id);
    app.unresolved_draft_generations
        .retain(|(id, _, _)| id != &pending.request.operation_id);
    app.unresolved_draft_forms
        .retain(|(id, _)| id != &pending.request.operation_id);
    let sync_unknown = [response.qrz_sync_state, response.lotw_sync_state]
        .iter()
        .any(|value| {
            matches!(
                LogQsoOnceSyncState::try_from(*value),
                Ok(LogQsoOnceSyncState::Pending | LogQsoOnceSyncState::Unknown)
            )
        });
    let qrz_failed =
        LogQsoOnceSyncState::try_from(response.qrz_sync_state) == Ok(LogQsoOnceSyncState::Failed);
    let lotw_failed =
        LogQsoOnceSyncState::try_from(response.lotw_sync_state) == Ok(LogQsoOnceSyncState::Failed);
    let sync_failed = qrz_failed || lotw_failed;
    let label = match state {
        Some(LogQsoOnceQsoState::Active) => "logged",
        Some(LogQsoOnceQsoState::Deleted) => "logged, now deleted",
        Some(LogQsoOnceQsoState::Purged) => "logged, now purged",
        _ => unreachable!(),
    };
    let suffix = match (qrz_failed, lotw_failed, sync_unknown) {
        (true, true, true) => "; QRZ/LoTW not sent; other sync needs review (F11)",
        (true, false, true) => "; QRZ not sent; LoTW needs review (F11)",
        (false, true, true) => "; LoTW not sent; QRZ needs review (F11)",
        (true, true, false) => "; QRZ/LoTW uploads not sent",
        (true, false, false) => "; QRZ upload not sent",
        (false, true, false) => "; LoTW upload not sent",
        (false, false, true) => "; remote sync needs review (F11)",
        (false, false, false) => "",
    };
    let notice = format!("QSO {label}: {}{suffix}", response.local_id);
    if sync_unknown || sync_failed || state != Some(LogQsoOnceQsoState::Active) {
        app.create_notice = Some(notice.clone());
    }
    app.set_status(notice);
    if (!pending.retry && pending_save_matches_form(app)) || matches_unknown_draft {
        reset_saved_form(app);
    }
    if modified_saved_draft {
        if let Some(saved) = &pending.request.qso {
            let call = saved.worked_callsign.trim();
            app.saved_draft_call = Some((app.draft_session, call.to_owned()));
            let action = if !app.is_saved_draft_call() {
                "F10 logs a new QSO"
            } else if state == Some(LogQsoOnceQsoState::Active) {
                "Use F3 and Enter to edit the saved QSO"
            } else {
                "Esc clears the basic form"
            };
            app.set_status(format!("{call} {label}. {action}{suffix}"));
        }
    }
    refresh_recent_qsos(app, event_tx, channel);
}

fn handle_rejected_create(app: &mut App, pending: safe_create::PendingCreate) {
    let initial_form = app
        .unresolved_draft_forms
        .iter()
        .find(|(id, _)| id == &pending.request.operation_id)
        .map(|(_, form)| form.clone())
        .or_else(|| {
            app.pending_save
                .as_ref()
                .and_then(|(form, id, _)| id.is_none().then_some(form.clone()))
        });
    let original_draft = app
        .unresolved_draft_generations
        .iter()
        .find(|(id, _, _)| id == &pending.request.operation_id)
        .map(|(_, generation, session)| (*generation, *session))
        .or_else(|| {
            app.pending_save.as_ref().and_then(|(_, id, generation)| {
                id.is_none()
                    .then_some((*generation, pending.draft_session?))
            })
        });
    let visible = app.editing_local_id.is_none()
        && original_draft.is_some_and(|(generation, session)| {
            generation == app.draft_generation && session == app.draft_session
        });
    let stored = app
        .rejected_dir
        .as_ref()
        .is_some_and(|dir| safe_create::persist_or_confirm(dir, &pending.request).is_ok());
    if !stored {
        retain_unknown_create(app, pending);
        app.set_error("QSO rejected. Cannot store its draft; F9 checks again");
        return;
    }
    let removed = app
        .operation_dir
        .as_ref()
        .is_some_and(|dir| safe_create::remove(dir, &pending.request).is_ok());
    if !removed {
        retain_unknown_create(app, pending);
        app.set_error("QSO rejected. Cannot remove recovery file; F9 checks again");
        return;
    }
    app.unresolved_creates
        .retain(|request| request.operation_id != pending.request.operation_id);
    app.unresolved_draft_generations
        .retain(|(id, _, _)| id != &pending.request.operation_id);
    app.unresolved_draft_forms
        .retain(|(id, _)| id != &pending.request.operation_id);
    app.pending_save = None;
    if let (Some((_, session)), Some(form)) = (original_draft, initial_form) {
        if app.editing_local_id.is_none() && session == app.draft_session {
            app.recovered_draft = Some((pending.request.clone(), form, session));
        }
    }
    if !app
        .rejected_creates
        .iter()
        .any(|request| request.operation_id == pending.request.operation_id)
    {
        app.rejected_creates.push(pending.request);
    }
    if visible {
        app.set_error("QSO rejected. Check the fields and save again");
    } else {
        app.set_error("QSO rejected. Draft saved for review");
    }
}

fn restore_rejected_create(app: &mut App, lookup_tx: &crate::events::LookupSender) {
    let Some(request) = app.rejected_creates.first().cloned() else {
        return;
    };
    let Some(qso) = request.qso.clone() else {
        app.set_error("Rejected draft has no QSO");
        return;
    };
    let row = grpc::recent_qso_from_record(qso);
    load_record_into_form(app, &row, "", lookup_tx);
    app.editing_local_id = None;
    app.editing_initial_form = None;
    app.editing_source_record = None;
    app.form.local_id.clear();
    app.qso_timer_active = false;
    app.recovered_draft = Some((request, app.form.clone(), app.draft_session));
    app.set_status("Rejected draft restored. Check fields before saving");
}

fn discard_rejected_create(app: &mut App) {
    let Some(request) = app.rejected_creates.first().cloned() else {
        return;
    };
    if app
        .rejected_dir
        .as_ref()
        .is_none_or(|dir| safe_create::remove(dir, &request).is_err())
    {
        app.set_error("Cannot discard rejected draft");
        return;
    }
    app.rejected_creates
        .retain(|item| item.operation_id != request.operation_id);
    app.set_status("Rejected draft discarded");
}

fn is_canonical_uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| !id.is_nil() && id.to_string() == value)
}

fn valid_sync_state(value: i32, requested: bool) -> bool {
    use qsoripper_core::proto::qsoripper::services::LogQsoOnceSyncState;
    match LogQsoOnceSyncState::try_from(value) {
        Ok(LogQsoOnceSyncState::NotRequested) => !requested,
        Ok(
            LogQsoOnceSyncState::Pending
            | LogQsoOnceSyncState::Succeeded
            | LogQsoOnceSyncState::Failed
            | LogQsoOnceSyncState::Unknown,
        ) => requested,
        _ => false,
    }
}

/// Cycle the focused selector one step to the left (decreasing index).
fn cycle_left(app: &mut App) {
    match app.form.focused {
        Field::Band => {
            app.form.band_idx = if app.form.band_idx == 0 {
                BANDS.len().saturating_sub(1)
            } else {
                app.form.band_idx - 1
            };
            app.form.on_band_change();
        }
        Field::Mode => {
            app.form.mode_idx = if app.form.mode_idx == 0 {
                MODES.len().saturating_sub(1)
            } else {
                app.form.mode_idx - 1
            };
            app.form.on_mode_change();
        }
        _ => {}
    }
}

/// Cycle the focused selector one step to the right (increasing index).
fn cycle_right(app: &mut App) {
    match app.form.focused {
        Field::Band => {
            app.form.band_idx = (app.form.band_idx + 1) % BANDS.len();
            app.form.on_band_change();
        }
        Field::Mode => {
            app.form.mode_idx = (app.form.mode_idx + 1) % MODES.len();
            app.form.on_mode_change();
        }
        _ => {}
    }
}

/// Spawn a task to refresh the recent QSOs list and forward the result to the event channel.
fn refresh_logbook(
    app: &mut App,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    channel: &tonic::transport::Channel,
) {
    app.trash.refresh(event_tx, channel);
    refresh_recent_qsos(app, event_tx, channel);
}

fn refresh_recent_qsos(
    app: &mut App,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    channel: &tonic::transport::Channel,
) {
    if app.refresh_inflight {
        app.refresh_again = true;
        return;
    }
    app.refresh_inflight = true;
    app.portable.records_changed(portable::Remote {
        channel,
        events: event_tx,
    });
    app.last_refresh = std::time::Instant::now();
    let tx = event_tx.clone();
    let channel = channel.clone();
    tokio::spawn(async move {
        let event = match tokio::time::timeout(
            std::time::Duration::from_secs(25),
            grpc::list_recent_qsos(channel, 0),
        )
        .await
        {
            Ok(Ok(qsos)) => AppEvent::RecentQsos(qsos),
            Ok(Err(error)) => AppEvent::RecentQsosFailed(error.to_string()),
            Err(_) => AppEvent::RecentQsosFailed("request timed out".into()),
        };
        let _ = tx.send(event);
    });
}

fn spawn_upload_list(
    session: u64,
    identity: Option<String>,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    channel: &tonic::transport::Channel,
) {
    let tx = event_tx.clone();
    let channel = channel.clone();
    tokio::spawn(async move {
        let result = grpc::list_unresolved_uploads(channel, identity).await;
        let _ = tx.send(AppEvent::UploadsListed { session, result });
    });
}

fn same_qso_records(left: &[app::RecentQso], right: &[app::RecentQso]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(a, b)| a.source_record == b.source_record)
}

fn cancel_changed_delete(app: &mut App, rows: &[app::RecentQso]) {
    let Some(id) = app.delete_candidate_id.as_deref() else {
        return;
    };
    if app.delete_inflight {
        return;
    }
    let unchanged = app.find_qso_by_id(id).is_some_and(|target| {
        rows.iter()
            .any(|row| row.local_id == id && row.source_record == target.source_record)
    });
    if !unchanged {
        app.view = app::View::LogEntry;
        app.delete_candidate_id = None;
        app.set_error("Delete canceled. The selected QSO changed. Check the log.");
    }
}

fn selection_valid(app: &App) -> bool {
    app.qso_selected
        .is_none_or(|index| index < app.filtered_qsos().len())
}

fn complete_refresh(
    app: &mut App,
    event_tx: &mpsc::UnboundedSender<AppEvent>,
    channel: &tonic::transport::Channel,
) {
    app.refresh_inflight = false;
    if std::mem::take(&mut app.refresh_again) {
        refresh_recent_qsos(app, event_tx, channel);
    }
}

/// Apply a complete rig operating tuple to a new QSO draft.
fn apply_rig_snapshot(app: &mut App, rig: Option<app::RigInfo>) {
    use crate::app::RigStatus;

    let Some(ref info) = rig else {
        app.rig_info = rig;
        return;
    };

    let should_populate = info.status == RigStatus::Connected
        && app.rig_control_enabled
        && app.form.spot_review.is_none()
        && app.editing_local_id.is_none();

    if should_populate {
        if let Some((band_idx, mode_idx)) = rig_operating_fields(info) {
            app.form.band_idx = band_idx;
            let mode_changed = mode_idx != app.form.mode_idx;
            if mode_changed {
                let old_default = form::default_rst_for_mode(app.form.mode_idx);
                let new_default = form::default_rst_for_mode(mode_idx);
                if !app.form.report_ownership.sent && app.form.rst_sent == old_default {
                    app.form.rst_sent = new_default.into();
                }
                if !app.form.report_ownership.received && app.form.rst_rcvd == old_default {
                    app.form.rst_rcvd = new_default.into();
                }
                app.form.mode_idx = mode_idx;
            }
            let rig_submode = info.submode.as_deref().filter(|submode| {
                !submode.trim().is_empty()
                    && info
                        .mode
                        .as_deref()
                        .and_then(qsoripper_core::domain::mode::mode_from_adif)
                        .is_some_and(|mode| {
                            qsoripper_core::domain::mode::is_known_submode(mode, submode)
                        })
            });
            if let Some(submode) = rig_submode {
                app.form.submode_override = submode.to_string();
            } else if mode_changed {
                app.form.submode_override.clear();
            }
            app.form.frequency_mhz = grpc::format_frequency_mhz(info.frequency_hz);
            app.form.rig_frequency_rx_hz = info.frequency_rx_hz;
            app.form.rig_band_rx.clone_from(&info.band_rx);
            app.last_rig_split = Some((info.frequency_rx_hz, info.band_rx.clone()));
        }

        if app.form.callsign.is_empty() {
            let power_still_auto = app
                .last_auto_rig_tx_power
                .as_deref()
                .is_some_and(|last| last == app.form.tx_power);
            if let Some(power_watts) = info
                .tx_power_watts
                .filter(|power| power.is_finite() && *power >= 0.0)
            {
                if app.form.tx_power.is_empty() || power_still_auto {
                    let formatted = format_power_watts(power_watts);
                    app.form.tx_power.clone_from(&formatted);
                    app.last_auto_rig_tx_power = Some(formatted);
                }
            } else if power_still_auto {
                app.form.tx_power.clear();
                app.last_auto_rig_tx_power = None;
            }
        }
    }

    app.rig_info = rig;
}

fn rig_operating_fields(info: &app::RigInfo) -> Option<(usize, usize)> {
    if info.frequency_hz == 0 {
        return None;
    }
    let band_idx = BANDS
        .iter()
        .position(|band| Some(*band) == info.band.as_deref())?;
    let mode = match (info.mode.as_deref()?, info.submode.as_deref()) {
        ("MFSK", Some("FT4")) => "FT4",
        ("PSK", Some("PSK31")) => "PSK31",
        (mode, _) => mode,
    };
    let mode_idx = MODES.iter().position(|candidate| *candidate == mode)?;
    Some((band_idx, mode_idx))
}

fn format_power_watts(power_watts: f64) -> String {
    let formatted = format!("{power_watts:.3}");
    formatted
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::unchecked_duration_subtraction,
    clippy::items_after_statements
)]
mod tests {
    #[tokio::test]
    async fn explicit_default_report_survives_rig_and_manual_mode_changes() {
        for field in [Field::RstSent, Field::RstRcvd] {
            let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
            let (lookup_tx, _lookup_rx) = make_watch();
            let (rig_tx, _rig_rx) = make_rig_watch();
            let mut app = make_app();
            app.form.focused = field;
            app.form.field_selected = true;
            for ch in ['5', '9'] {
                handle_key(
                    &mut app,
                    make_key(KeyCode::Char(ch)),
                    &tx,
                    &lookup_tx,
                    &rig_tx,
                    "",
                );
            }
            app.form.callsign = "N0CALL".into();

            apply_rig_snapshot(
                &mut app,
                Some(rig_snapshot(7_030_000, Some("40M"), Some("CW"))),
            );
            match field {
                Field::RstSent => {
                    assert_eq!(app.form.rst_sent, "59");
                    assert_eq!(app.form.rst_rcvd, "599");
                }
                Field::RstRcvd => {
                    assert_eq!(app.form.rst_sent, "599");
                    assert_eq!(app.form.rst_rcvd, "59");
                }
                _ => unreachable!(),
            }

            app.form.focused = Field::Mode;
            handle_key(
                &mut app,
                make_key(KeyCode::Char('s')),
                &tx,
                &lookup_tx,
                &rig_tx,
                "",
            );
            handle_key(
                &mut app,
                make_key(KeyCode::Right),
                &tx,
                &lookup_tx,
                &rig_tx,
                "",
            );
            match field {
                Field::RstSent => {
                    assert_eq!(app.form.rst_sent, "59");
                    assert_eq!(app.form.rst_rcvd, "599");
                }
                Field::RstRcvd => {
                    assert_eq!(app.form.rst_sent, "599");
                    assert_eq!(app.form.rst_rcvd, "59");
                }
                _ => unreachable!(),
            }
        }
    }

    #[tokio::test]
    async fn reset_clears_report_ownership_for_the_next_draft() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        for clear_with_escape in [false, true] {
            let mut app = make_app();
            app.form.focused = Field::RstSent;
            app.form.field_selected = true;
            for ch in ['5', '9'] {
                handle_key(
                    &mut app,
                    make_key(KeyCode::Char(ch)),
                    &tx,
                    &lookup_tx,
                    &rig_tx,
                    "",
                );
            }
            assert!(app.form.report_ownership.sent);
            if clear_with_escape {
                handle_key(
                    &mut app,
                    make_key(KeyCode::Esc),
                    &tx,
                    &lookup_tx,
                    &rig_tx,
                    "",
                );
            } else {
                reset_saved_form(&mut app);
            }
            assert!(!app.form.report_ownership.sent);
            assert!(!app.form.report_ownership.received);
            apply_rig_snapshot(
                &mut app,
                Some(rig_snapshot(7_030_000, Some("40M"), Some("CW"))),
            );
            assert_eq!(app.form.rst_sent, "599");
            assert_eq!(app.form.rst_rcvd, "599");
        }
    }

    #[tokio::test]
    async fn identical_selected_report_edit_is_a_new_inflight_draft() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.callsign = "N0CALL".into();
        app.form.rst_sent = "5".into();
        app.form.focused = Field::RstSent;
        app.form.field_selected = true;
        app.pending_save = Some((app.form.clone(), None, app.draft_generation));

        handle_key(
            &mut app,
            make_key(KeyCode::Char('5')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.rst_sent, "5");
        assert!(app.form.report_ownership.sent);
        assert_eq!(app.draft_generation, 1);
        assert!(!app.pending_save.as_ref().unwrap().0.report_ownership.sent);
        handle_event(
            &mut app,
            AppEvent::QsoLogged("q1".into()),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.callsign, "N0CALL");
        assert!(app.form.report_ownership.sent);
    }

    #[tokio::test]
    async fn historical_edit_mode_changes_keep_existing_report_reset_behavior() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.editing_local_id = Some("stored-qso".into());
        app.form.focused = Field::RstSent;
        app.form.field_selected = true;
        handle_key(
            &mut app,
            make_key(KeyCode::Char('5')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Char('9')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(!app.form.report_ownership.sent);
        app.form.focused = Field::Mode;
        handle_key(
            &mut app,
            make_key(KeyCode::Char('c')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.rst_sent, "599");
        assert_eq!(app.form.rst_rcvd, "599");
    }

    #[tokio::test]
    async fn ignored_report_keys_do_not_claim_ownership() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.focused = Field::RstSent;
        app.form.field_cursor = 0;
        handle_key(
            &mut app,
            make_key(KeyCode::Backspace),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key_with_mod(KeyCode::Char('a'), KeyModifiers::CONTROL),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        app.view = View::Help;
        handle_key(
            &mut app,
            make_key(KeyCode::Char('9')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(!app.form.report_ownership.sent);
        assert_eq!(app.form.rst_sent, "59");
    }

    #[tokio::test]
    async fn explicitly_cleared_report_stays_empty_after_rig_update() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.focused = Field::RstRcvd;
        handle_key(
            &mut app,
            make_key_with_mod(KeyCode::Backspace, KeyModifiers::CONTROL),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.form.rst_rcvd.is_empty());
        assert!(app.form.report_ownership.received);
        apply_rig_snapshot(
            &mut app,
            Some(rig_snapshot(7_030_000, Some("40M"), Some("CW"))),
        );
        assert_eq!(app.form.rst_sent, "599");
        assert!(app.form.rst_rcvd.is_empty());
    }

    #[test]
    fn reset_after_saving_retains_the_operating_frequency() {
        let mut app = make_app();
        app.form.frequency_mhz = "14.074.123".into();

        reset_saved_form(&mut app);

        assert_eq!(app.form.frequency_mhz, "14.074.123");
    }

    #[test]
    fn reset_after_edit_or_manual_save_does_not_carry_split_fields() {
        for (editing, rig_enabled) in [(true, true), (false, false), (false, true)] {
            let mut app = make_app();
            app.form.rig_frequency_rx_hz = Some(7_032_000);
            app.form.rig_band_rx = Some("40M".into());
            app.rig_control_enabled = rig_enabled;
            if editing {
                app.editing_local_id = Some("stored-qso".into());
            }
            if editing || !rig_enabled {
                app.last_rig_split = Some((Some(7_032_000), Some("40M".into())));
            }

            reset_saved_form(&mut app);

            assert_eq!(app.form.rig_frequency_rx_hz, None);
            assert_eq!(app.form.rig_band_rx, None);
        }
    }

    #[test]
    fn reset_after_saving_cw_restores_cw_signal_reports() {
        let mut app = make_app();
        app.form.mode_idx = MODES.iter().position(|mode| *mode == "CW").unwrap();
        app.form.rst_sent = "579".into();
        app.form.rst_rcvd = "559".into();
        reset_saved_form(&mut app);
        assert_eq!(MODES[app.form.mode_idx], "CW");
        assert_eq!(app.form.rst_sent, "599");
        assert_eq!(app.form.rst_rcvd, "599");
    }
    #[tokio::test]
    async fn extra_fields_editor_applies_multiline_value() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.view = View::Advanced;
        app.form.focused = Field::ExtraFields;
        handle_key(
            &mut app,
            make_key(KeyCode::Enter),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.extra_fields_editor.is_some());
        handle_key(
            &mut app,
            make_key_with_mod(KeyCode::Char('n'), KeyModifiers::CONTROL),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Char('A')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Tab),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Char('x')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Enter),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Char('y')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key_with_mod(KeyCode::Char('s'), KeyModifiers::CONTROL),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.extra_fields_editor.is_none());
        assert_eq!(
            app.form
                .extra_field_rows
                .as_ref()
                .unwrap()
                .first()
                .unwrap()
                .value,
            "x\ny"
        );
        assert!(matches!(app.view, View::Advanced));
        assert_eq!(app.form.focused, Field::ExtraFields);
    }

    #[tokio::test]
    async fn metadata_extra_fields_shortcut_selects_editor() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.view = View::Advanced;
        app.form.advanced_tab = AdvancedTab::Metadata;
        handle_key(
            &mut app,
            make_key_with_mod(KeyCode::Char('e'), KeyModifiers::ALT),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.focused, Field::ExtraFields);
        handle_key(
            &mut app,
            make_key(KeyCode::Enter),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.extra_fields_editor.is_some());
    }

    #[tokio::test]
    async fn cancelling_extra_fields_editor_preserves_original_form() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.view = View::Advanced;
        app.form.focused = Field::ExtraFields;
        app.form.extra_field_rows = Some(vec![extra_fields::ExtraFieldRow {
            key: "APP".into(),
            value: "before\nOTHER=value".into(),
        }]);
        handle_key(
            &mut app,
            make_key(KeyCode::Enter),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Tab),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Char('x')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Esc),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.extra_fields_editor.is_none());
        assert_eq!(
            app.form
                .extra_field_rows
                .as_ref()
                .unwrap()
                .first()
                .unwrap()
                .value,
            "before\nOTHER=value"
        );
    }

    #[tokio::test]
    async fn pending_save_does_not_discard_extra_field_editor_changes() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.view = View::Advanced;
        app.form.focused = Field::ExtraFields;
        app.form.callsign = "K1TEST".into();
        app.pending_save = Some((app.form.clone(), None, app.draft_generation));
        handle_key(
            &mut app,
            make_key(KeyCode::Enter),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key_with_mod(KeyCode::Char('n'), KeyModifiers::CONTROL),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Char('A')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_event(
            &mut app,
            AppEvent::QsoLogged("id".into()),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.callsign, "K1TEST");
        assert_eq!(
            app.extra_fields_editor
                .as_ref()
                .unwrap()
                .rows
                .first()
                .unwrap()
                .key,
            "A"
        );
    }

    #[tokio::test]
    async fn too_small_terminal_blocks_form_input_but_allows_quit() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.terminal_too_small = true;
        handle_key(
            &mut app,
            make_key(KeyCode::Char('K')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.form.callsign.is_empty());
        handle_key(
            &mut app,
            make_key_with_mod(KeyCode::Char('q'), KeyModifiers::CONTROL),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(!app.running);
    }
    #[tokio::test]
    async fn rig_poll_keeps_frequency_manually_entered_before_callsign() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.focused = Field::FrequencyMhz;
        app.form.field_selected = true;
        handle_key(
            &mut app,
            make_key(KeyCode::Char('7')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        apply_rig_snapshot(
            &mut app,
            Some(app::RigInfo {
                frequency_display: "14.225.000".into(),
                frequency_hz: 14_225_000,
                band: None,
                mode: None,
                submode: None,
                frequency_rx_hz: None,
                band_rx: None,
                tx_power_watts: None,
                status: app::RigStatus::Connected,
                error_message: None,
            }),
        );
        assert_eq!(app.form.frequency_mhz, "7");
    }
    #[tokio::test]
    async fn help_and_ignored_control_keys_do_not_claim_lookup_fields() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.worked_grid = "FN31".into();
        app.lookup_owned_fields.push(Field::WorkedGrid);
        app.form.focused = Field::WorkedGrid;
        handle_key(
            &mut app,
            make_key_with_mod(KeyCode::Char('a'), KeyModifiers::CONTROL),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        app.view = View::Help;
        handle_key(
            &mut app,
            make_key(KeyCode::Char('x')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        clear_lookup_owned_fields(&mut app);
        assert!(app.form.worked_grid.is_empty());
    }
    #[test]
    fn loading_an_edit_discards_previous_lookup_ownership() {
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        app.lookup_owned_fields.push(Field::WorkedGrid);
        app.lookup_manual_fields.push(Field::WorkedName);
        let mut qso = make_qso("1", "K7ABC");
        qso.source_record.worked_grid = Some("FN31".into());
        app.recent_qsos.push(qso);
        load_qso_into_form(&mut app, "1", &lookup_tx);
        clear_lookup_owned_fields(&mut app);
        assert_eq!(app.form.worked_grid, "FN31");
        assert!(app.lookup_manual_fields.is_empty());
    }
    #[tokio::test]
    async fn engine_owned_fields_are_not_editable() {
        for field in [
            Field::StationCallsign,
            Field::SnapshotGrid,
            Field::QrzLogId,
            Field::LotwReceived,
        ] {
            let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
            let (lookup_tx, _lookup_rx) = make_watch();
            let (rig_tx, _rig_rx) = make_rig_watch();
            let mut app = make_app();
            app.view = app::View::Advanced;
            app.form.focused = field;
            handle_key(
                &mut app,
                make_key(KeyCode::Char('X')),
                &tx,
                &lookup_tx,
                &rig_tx,
                "",
            );
            assert!(app
                .status_message
                .as_ref()
                .is_some_and(|s| s.text.contains("managed by the engine")));
        }
    }
    #[test]
    fn changing_band_keeps_entered_signal_reports() {
        let mut form = LogForm::new();
        form.rst_sent = "57".into();
        form.rst_rcvd = "55".into();
        form.band_idx = 1;
        form.on_band_change();
        assert_eq!(form.rst_sent, "57");
        assert_eq!(form.rst_rcvd, "55");
    }

    #[tokio::test]
    async fn lookup_accepts_canonical_callsign_for_requested_alias() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.callsign = "K1ABC/P".into();
        let info = app::CallsignInfo {
            callsign: "K1ABC".into(),
            name: Some("Operator".into()),
            qth: None,
            grid: None,
            country: None,
            cq_zone: None,
            dxcc: None,
        };
        handle_event(
            &mut app,
            AppEvent::LookupResult {
                generation: 0,
                callsign: "K1ABC/P".into(),
                result: Ok(Some(info)),
            },
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.worked_name, "Operator");
    }

    #[tokio::test]
    async fn list_failure_displays_error_without_clearing_existing_list() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_event(
            &mut app,
            AppEvent::RecentQsosFailed("disconnected".into()),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app
            .status_message
            .as_ref()
            .is_some_and(|s| s.text.contains("disconnected")));
    }
    #[tokio::test]
    async fn changing_callsign_discards_only_values_owned_by_old_lookup() {
        let mut app = make_app();
        app.form.callsign = "W1AAA".into();
        let info = app::CallsignInfo {
            callsign: "W1AAA".into(),
            name: Some("Old Name".into()),
            qth: None,
            grid: Some("FN31".into()),
            country: None,
            cq_zone: None,
            dxcc: None,
        };
        apply_lookup_result(&mut app, Some(info));
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        app.form.focused = Field::WorkedName;
        app.form.field_selected = true;
        handle_key(
            &mut app,
            make_key(KeyCode::Char('M')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        clear_lookup_owned_fields(&mut app);
        assert_eq!(app.form.worked_name, "M");
        assert!(app.form.worked_grid.is_empty());
        assert!(app.lookup_result.is_none());
    }
    #[test]
    fn rejects_unknown_engine_even_with_endpoint_override() {
        let args = [
            "qsoripper-tui",
            "--engine",
            "dotent",
            "--endpoint",
            "http://localhost:1234",
        ]
        .map(str::to_string);
        assert!(super::validate_arguments(&args, None).is_err());
    }

    #[test]
    fn launcher_id_does_not_override_the_engine_endpoint() {
        let args = [
            "qsoripper-tui",
            "--endpoint",
            "http://localhost:1234",
            "--launcher-id",
            "65497299-453c-4026-b85a-703259d1332e",
        ]
        .map(str::to_string);
        assert!(super::validate_arguments(&args, None).is_ok());
        assert_eq!(
            super::resolve_endpoint_from_args_and_env(args, |_| None),
            "http://localhost:1234"
        );
        assert!(super::validate_arguments(
            &[
                "qsoripper-tui".into(),
                "--launcher-id".into(),
                "invalid".into()
            ],
            None
        )
        .is_err());
    }

    #[test]
    fn rejects_missing_engine_or_endpoint_value() {
        for option in ["--engine", "--endpoint", "--launcher-id"] {
            let args = ["qsoripper-tui".to_string(), option.to_string()];
            assert!(super::validate_arguments(&args, None).is_err());
        }
    }

    #[test]
    fn rejects_unknown_engine_from_environment() {
        assert!(super::validate_arguments(&["qsoripper-tui".into()], Some("dotent")).is_err());
    }
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
    use tokio::sync::{mpsc, watch};

    use super::*;

    #[tokio::test]
    async fn conflicting_save_keeps_a_newer_draft_on_cancel() {
        use qsoripper_core::proto::qsoripper::{
            domain::QsoRecord,
            services::{QsoMergeConflict, QsoMergeConflictGroup},
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        let mut saved = LogForm::new();
        saved.callsign = "K1OLD".into();
        app.pending_save = Some((saved, Some("q1".into()), 3));
        app.form.callsign = "K1NEXT".into();
        app.draft_generation = 4;
        let base = QsoRecord {
            local_id: "q1".into(),
            comment: Some("original".into()),
            ..Default::default()
        };
        let mut desired = base.clone();
        desired.comment = Some("mine".into());
        let mut current = base.clone();
        current.comment = Some("theirs".into());
        handle_event(
            &mut app,
            AppEvent::QsoUpdateConflict {
                base: Box::new(base),
                desired: Box::new(desired),
                conflict: Box::new(QsoMergeConflict {
                    current_qso: Some(current),
                    groups: vec![QsoMergeConflictGroup {
                        field_paths: vec!["comment".into()],
                        extra_field_keys: Vec::new(),
                    }],
                }),
            },
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.conflict_review.is_some());
        handle_key(
            &mut app,
            make_key(KeyCode::Enter),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.pending_save.is_none());
        handle_key(
            &mut app,
            make_key(KeyCode::Esc),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.conflict_review.is_none());
        assert_eq!(app.form.callsign, "K1NEXT");
    }

    #[tokio::test]
    async fn committed_edit_rebases_later_input_on_submitted_values() {
        use qsoripper_core::proto::qsoripper::domain::QsoRecord;
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.editing_local_id = Some("q1".into());
        app.form.comment = "submitted".into();
        let submitted_form = app.form.clone();
        app.pending_save = Some((submitted_form, Some("q1".into()), 3));
        app.draft_generation = 4;
        app.form.comment = "later edit".into();
        let submitted = QsoRecord {
            local_id: "q1".into(),
            comment: Some("submitted".into()),
            ..Default::default()
        };
        let mut stored = submitted.clone();
        stored.worked_grid = Some("JO31".into());
        handle_event(
            &mut app,
            AppEvent::QsoUpdateCommitted {
                submitted: Box::new(submitted),
                stored: Box::new(stored),
            },
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.comment, "later edit");
        assert_eq!(
            app.editing_initial_form.as_ref().unwrap().comment,
            "submitted"
        );
        assert_eq!(
            app.editing_source_record
                .as_ref()
                .unwrap()
                .comment
                .as_deref(),
            Some("submitted")
        );
        assert_eq!(
            app.editing_source_record.as_ref().unwrap().worked_grid,
            None
        );
    }

    #[tokio::test]
    async fn conflict_requires_each_choice_and_keeps_review_while_saving() {
        use qsoripper_core::proto::qsoripper::{
            domain::QsoRecord,
            services::{QsoMergeConflict, QsoMergeConflictGroup},
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        let qso = QsoRecord {
            local_id: "q1".into(),
            worked_callsign: "K1OLD".into(),
            ..Default::default()
        };
        let conflict = QsoMergeConflict {
            current_qso: Some(qso.clone()),
            groups: vec![
                QsoMergeConflictGroup {
                    field_paths: vec!["comment".into()],
                    extra_field_keys: Vec::new(),
                },
                QsoMergeConflictGroup {
                    field_paths: vec!["notes".into()],
                    extra_field_keys: Vec::new(),
                },
            ],
        };
        app.conflict_review = Some(
            conflict::ConflictReview::new(
                qso.clone(),
                qso,
                conflict,
                app.form.clone(),
                Some("q1".into()),
                2,
            )
            .unwrap(),
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Char('1')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Enter),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.pending_save.is_none());
        handle_key(
            &mut app,
            make_key(KeyCode::Down),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Char('2')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Enter),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.pending_save.is_some());
        assert!(app.conflict_review.is_some());
        handle_key(
            &mut app,
            make_key(KeyCode::Esc),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.conflict_review.is_some());
    }

    #[tokio::test]
    async fn loading_a_qso_requires_confirmation_for_an_unsaved_draft() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.recent_qsos.push(make_qso("q1", "K1SAVED"));
        app.form.callsign = "K1DRAFT".into();
        app.form.notes = "keep this".into();
        app.qso_list_focused = true;
        app.qso_selected = Some(0);
        handle_key(
            &mut app,
            make_key(KeyCode::Enter),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.pending_load.is_some());
        assert_eq!(app.form.callsign, "K1DRAFT");
        handle_key(
            &mut app,
            make_key(KeyCode::Esc),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.pending_load.is_none());
        assert_eq!(app.form.notes, "keep this");
        handle_key(
            &mut app,
            make_key(KeyCode::Enter),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Char('y')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.pending_load.is_none());
        assert_eq!(app.form.callsign, "K1SAVED");
    }

    #[test]
    fn unchanged_logger_defaults_do_not_trigger_draft_warning() {
        let app = make_app();
        assert!(!has_unsaved_draft(&app));
    }

    #[test]
    fn summit_contact_does_not_inherit_lookup_grid_while_editing() {
        let mut app = make_app();
        app.form.callsign = "W1AW".into();
        app.editing_source_record = Some(qsoripper_core::proto::qsoripper::domain::QsoRecord {
            worked_callsign: "W1AW".into(),
            sota_ref: Some("W7O/CC-001".into()),
            ..Default::default()
        });
        apply_lookup_result(
            &mut app,
            Some(app::CallsignInfo {
                callsign: "W1AW".into(),
                name: None,
                qth: None,
                grid: Some("FN31".into()),
                country: None,
                cq_zone: None,
                dxcc: None,
            }),
        );
        assert!(app.form.worked_grid.is_empty());
    }

    #[test]
    fn portable_call_lookup_does_not_fill_grid() {
        for callsign in ["W1AW/8", "W1AW/P", "W1AW/M", "DX/W1AW"] {
            let mut app = make_app();
            app.form.callsign = callsign.into();
            let info = app::CallsignInfo {
                callsign: "W1AW".into(),
                name: None,
                qth: None,
                grid: Some("FN31".into()),
                country: None,
                cq_zone: None,
                dxcc: None,
            };
            apply_lookup_result(&mut app, Some(info));
            assert!(app.form.worked_grid.is_empty(), "{callsign}");
        }
    }

    #[tokio::test]
    async fn filtered_cache_tracks_refresh_and_background_name_enrichment() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.search_text = "alice".into();
        app.form.callsign = "K7ABC".into();
        app.editing_local_id = Some("1".into());
        app.recent_qsos.push(make_qso("1", "K7ABC"));
        assert!(app.filtered_qso_indices().is_empty());

        handle_event(
            &mut app,
            name_lookup("K7ABC", "Alice"),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(&*app.filtered_qso_indices(), &[0]);

        let mut replacement = make_qso("2", "W1XYZ");
        replacement.name = Some("Bob".into());
        handle_event(
            &mut app,
            AppEvent::RecentQsos(vec![replacement]),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.filtered_qso_indices().is_empty());
    }
    use crate::app::{App, RecentQso, View};
    use crate::events::AppEvent;
    use crate::form::Field;

    fn name_lookup(callsign: &str, name: &str) -> AppEvent {
        AppEvent::LookupResult {
            generation: 0,
            callsign: callsign.into(),
            result: Ok(Some(app::CallsignInfo {
                callsign: callsign.into(),
                name: Some(name.into()),
                qth: None,
                grid: None,
                country: None,
                cq_zone: None,
                dxcc: None,
            })),
        }
    }

    fn make_key(code: KeyCode) -> KeyEvent {
        KeyEvent {
            code,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    fn make_key_with_mod(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    fn make_app() -> App {
        App::new("http://localhost:50051".to_string())
    }

    fn make_watch() -> (crate::events::LookupSender, crate::events::LookupReceiver) {
        watch::channel(None)
    }

    fn make_rig_watch() -> (watch::Sender<bool>, watch::Receiver<bool>) {
        watch::channel(true)
    }

    fn make_qso(id: &str, callsign: &str) -> RecentQso {
        use qsoripper_core::proto::qsoripper::domain::QsoRecord;
        RecentQso {
            local_id: id.to_string(),
            date: "2026-07-08".to_string(),
            utc: "12:00".to_string(),
            callsign: callsign.to_string(),
            band: "20M".to_string(),
            mode: "SSB".to_string(),
            rst_sent: "59".to_string(),
            rst_rcvd: "59".to_string(),
            country: None,
            grid: None,
            name: None,
            source_record: QsoRecord {
                local_id: id.to_string(),
                worked_callsign: callsign.to_string(),
                ..Default::default()
            },
        }
    }

    #[test]
    fn panic_cleanup_guard_runs_on_unwind() {
        let cleaned = Arc::new(AtomicBool::new(false));
        let cleaned_in_guard = Arc::clone(&cleaned);
        let panic_result = std::panic::catch_unwind(move || {
            let _guard = PanicCleanupGuard::new(move || {
                cleaned_in_guard.store(true, Ordering::SeqCst);
            });
            std::panic::resume_unwind(Box::new("boom"));
        });

        assert!(panic_result.is_err());
        assert!(cleaned.load(Ordering::SeqCst));
    }

    #[test]
    fn panic_cleanup_guard_disarm_skips_cleanup() {
        let cleaned = Arc::new(AtomicBool::new(false));
        let cleaned_in_guard = Arc::clone(&cleaned);
        {
            let mut guard = PanicCleanupGuard::new(move || {
                cleaned_in_guard.store(true, Ordering::SeqCst);
            });
            guard.disarm();
        }
        assert!(!cleaned.load(Ordering::SeqCst));
    }

    fn resolve_endpoint_from<const ARG_COUNT: usize, const ENV_COUNT: usize>(
        cli_args: [&str; ARG_COUNT],
        env: [(&str, &str); ENV_COUNT],
    ) -> String {
        use std::collections::HashMap;

        let resolved_args = cli_args.into_iter().map(str::to_string).collect::<Vec<_>>();
        let env_map = env
            .into_iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect::<HashMap<_, _>>();

        resolve_endpoint_from_args_and_env(resolved_args, |key| env_map.get(key).cloned())
    }

    #[test]
    fn parse_endpoint_arg_defaults() {
        let ep = resolve_endpoint_from(["qsoripper-tui"], []);
        assert_eq!(ep, DEFAULT_RUST_ENDPOINT);
    }

    #[test]
    fn parse_endpoint_arg_uses_dotnet_engine_default() {
        let ep = resolve_endpoint_from(["qsoripper-tui", "--engine", "dotnet"], []);
        assert_eq!(ep, DEFAULT_DOTNET_ENDPOINT);
    }

    #[test]
    fn parse_endpoint_arg_uses_canonical_dotnet_engine_id_default() {
        let ep = resolve_endpoint_from(["qsoripper-tui", "--engine", "dotnet-aspnet"], []);
        assert_eq!(ep, DEFAULT_DOTNET_ENDPOINT);
    }

    #[test]
    fn parse_endpoint_arg_uses_canonical_rust_engine_id_default() {
        let ep = resolve_endpoint_from(["qsoripper-tui", "--engine", "rust-tonic"], []);
        assert_eq!(ep, DEFAULT_RUST_ENDPOINT);
    }

    #[test]
    fn parse_endpoint_arg_prefers_explicit_endpoint() {
        let ep = resolve_endpoint_from(
            [
                "qsoripper-tui",
                "--engine",
                "dotnet",
                "--endpoint",
                "http://localhost:7777",
            ],
            [],
        );
        assert_eq!(ep, "http://localhost:7777");
    }

    #[test]
    fn parse_endpoint_arg_prefers_endpoint_env() {
        let ep = resolve_endpoint_from(
            ["qsoripper-tui", "--engine", "dotnet"],
            [(ENDPOINT_ENV_VAR, "http://localhost:9090")],
        );
        assert_eq!(ep, "http://localhost:9090");
    }

    #[test]
    fn parse_endpoint_arg_uses_engine_env_default() {
        let ep = resolve_endpoint_from(["qsoripper-tui"], [(ENGINE_ENV_VAR, "dotnet")]);
        assert_eq!(ep, DEFAULT_DOTNET_ENDPOINT);
    }

    #[test]
    fn jump_to_field_callsign() {
        let mut app = make_app();
        jump_to_field(&mut app, 'c');
        assert_eq!(app.form.focused, Field::Callsign);
        assert!(app.form.field_selected);
    }

    #[test]
    fn jump_to_field_band() {
        let mut app = make_app();
        jump_to_field(&mut app, 'b');
        assert_eq!(app.form.focused, Field::Band);
    }

    #[test]
    fn jump_to_field_mode() {
        let mut app = make_app();
        jump_to_field(&mut app, 'm');
        assert_eq!(app.form.focused, Field::Mode);
    }

    #[test]
    fn jump_to_field_rst_sent() {
        let mut app = make_app();
        jump_to_field(&mut app, 's');
        assert_eq!(app.form.focused, Field::RstSent);
    }

    #[test]
    fn jump_to_field_rst_rcvd() {
        let mut app = make_app();
        jump_to_field(&mut app, 'r');
        assert_eq!(app.form.focused, Field::RstRcvd);
    }

    #[test]
    fn jump_to_field_comment() {
        let mut app = make_app();
        jump_to_field(&mut app, 'o');
        assert_eq!(app.form.focused, Field::Comment);
    }

    #[test]
    fn jump_to_field_notes() {
        let mut app = make_app();
        jump_to_field(&mut app, 'n');
        assert_eq!(app.form.focused, Field::Notes);
    }

    #[test]
    fn jump_to_field_frequency() {
        let mut app = make_app();
        jump_to_field(&mut app, 'f');
        assert_eq!(app.form.focused, Field::FrequencyMhz);
    }

    #[test]
    fn jump_to_field_date() {
        let mut app = make_app();
        jump_to_field(&mut app, 'd');
        assert_eq!(app.form.focused, Field::Date);
    }

    #[test]
    fn jump_to_field_time() {
        let mut app = make_app();
        jump_to_field(&mut app, 't');
        assert_eq!(app.form.focused, Field::Time);
    }

    #[test]
    fn jump_to_field_time_off() {
        let mut app = make_app();
        jump_to_field(&mut app, 'e');
        assert_eq!(app.form.focused, Field::TimeOff);
    }

    #[test]
    fn jump_to_field_qth() {
        let mut app = make_app();
        jump_to_field(&mut app, 'q');
        assert_eq!(app.form.focused, Field::Qth);
    }

    #[test]
    fn jump_to_field_worked_name_opens_advanced() {
        let mut app = make_app();
        assert!(matches!(app.view, View::LogEntry));
        jump_to_field(&mut app, 'a');
        assert_eq!(app.form.focused, Field::WorkedName);
        assert_eq!(app.form.advanced_tab, AdvancedTab::Lookup);
        assert!(matches!(app.view, View::Advanced));
    }

    #[test]
    fn jump_to_field_worked_name_stays_advanced_when_already_advanced() {
        let mut app = make_app();
        app.view = View::Advanced;
        jump_to_field(&mut app, 'a');
        assert_eq!(app.form.focused, Field::WorkedName);
        assert_eq!(app.form.advanced_tab, AdvancedTab::Lookup);
        assert!(matches!(app.view, View::Advanced));
    }

    #[test]
    fn jump_to_field_unknown_char_does_nothing() {
        let mut app = make_app();
        let original_focused = app.form.focused;
        jump_to_field(&mut app, '?');
        assert_eq!(app.form.focused, original_focused);
    }

    #[test]
    fn jump_to_tab_1_switches_to_core() {
        let mut app = make_app();
        jump_to_field(&mut app, '1');
        assert!(matches!(app.view, View::Advanced));
        assert_eq!(app.form.advanced_tab, AdvancedTab::Core);
        assert_eq!(app.form.focused, Field::Callsign);
        assert!(app.form.field_selected);
        assert!(!app.qso_list_focused);
    }

    #[test]
    fn jump_to_tab_2_switches_to_lookup() {
        let mut app = make_app();
        jump_to_field(&mut app, '2');
        assert!(matches!(app.view, View::Advanced));
        assert_eq!(app.form.advanced_tab, AdvancedTab::Lookup);
        assert_eq!(app.form.focused, Field::WorkedOperatorCallsign);
        assert!(app.form.field_selected);
    }

    #[test]
    fn jump_to_tab_3_switches_to_qsl() {
        let mut app = make_app();
        jump_to_field(&mut app, '3');
        assert!(matches!(app.view, View::Advanced));
        assert_eq!(app.form.advanced_tab, AdvancedTab::Qsl);
        assert_eq!(app.form.focused, Field::QslSentStatus);
        assert!(app.form.field_selected);
    }

    #[test]
    fn jump_to_tab_4_switches_to_contest() {
        let mut app = make_app();
        jump_to_field(&mut app, '4');
        assert!(matches!(app.view, View::Advanced));
        assert_eq!(app.form.advanced_tab, AdvancedTab::Contest);
        assert_eq!(app.form.focused, Field::ContestId);
        assert!(app.form.field_selected);
    }

    #[test]
    fn jump_to_tab_5_switches_to_station() {
        let mut app = make_app();
        jump_to_field(&mut app, '5');
        assert!(matches!(app.view, View::Advanced));
        assert_eq!(app.form.advanced_tab, AdvancedTab::Station);
        assert_eq!(app.form.focused, Field::SnapshotStationCallsign);
        assert!(app.form.field_selected);
    }

    #[test]
    fn jump_to_field_exchange_uses_contest_context() {
        let mut app = make_app();
        app.view = View::Advanced;
        app.form.advanced_tab = AdvancedTab::Contest;
        jump_to_field(&mut app, 'o');
        assert_eq!(app.form.advanced_tab, AdvancedTab::Contest);
        assert_eq!(app.form.focused, Field::ExchangeSent);
        assert!(app.form.field_selected);
    }

    #[test]
    fn jump_to_field_skcc_opens_lookup_tab() {
        let mut app = make_app();
        jump_to_field(&mut app, 'k');
        assert!(matches!(app.view, View::Advanced));
        assert_eq!(app.form.advanced_tab, AdvancedTab::Lookup);
        assert_eq!(app.form.focused, Field::Skcc);
        assert!(app.form.field_selected);
    }

    #[test]
    fn jump_to_field_tx_power_opens_core_tab() {
        let mut app = make_app();
        jump_to_field(&mut app, 'w');
        assert!(matches!(app.view, View::Advanced));
        assert_eq!(app.form.advanced_tab, AdvancedTab::Core);
        assert_eq!(app.form.focused, Field::TxPower);
        assert!(app.form.field_selected);
    }

    #[test]
    fn jump_to_field_prop_mode_opens_contest_tab() {
        let mut app = make_app();
        jump_to_field(&mut app, 'p');
        assert!(matches!(app.view, View::Advanced));
        assert_eq!(app.form.advanced_tab, AdvancedTab::Contest);
        assert_eq!(app.form.focused, Field::PropMode);
        assert!(app.form.field_selected);
    }

    #[test]
    fn cycle_left_band_decrements() {
        let mut app = make_app();
        app.form.focused = Field::Band;
        app.form.band_idx = 5;
        cycle_left(&mut app);
        assert_eq!(app.form.band_idx, 4);
    }

    #[test]
    fn cycle_left_band_wraps_to_last() {
        let mut app = make_app();
        app.form.focused = Field::Band;
        app.form.band_idx = 0;
        cycle_left(&mut app);
        assert_eq!(app.form.band_idx, BANDS.len() - 1);
    }

    #[test]
    fn cycle_right_band_increments() {
        let mut app = make_app();
        app.form.focused = Field::Band;
        app.form.band_idx = 3;
        cycle_right(&mut app);
        assert_eq!(app.form.band_idx, 4);
    }

    #[test]
    fn cycle_right_band_wraps_to_zero() {
        let mut app = make_app();
        app.form.focused = Field::Band;
        app.form.band_idx = BANDS.len() - 1;
        cycle_right(&mut app);
        assert_eq!(app.form.band_idx, 0);
    }

    #[test]
    fn cycle_left_mode_decrements() {
        let mut app = make_app();
        app.form.focused = Field::Mode;
        app.form.mode_idx = 2;
        cycle_left(&mut app);
        assert_eq!(app.form.mode_idx, 1);
    }

    #[test]
    fn cycle_left_mode_wraps_to_last() {
        let mut app = make_app();
        app.form.focused = Field::Mode;
        app.form.mode_idx = 0;
        cycle_left(&mut app);
        assert_eq!(app.form.mode_idx, MODES.len() - 1);
    }

    #[test]
    fn cycle_right_mode_wraps_to_zero() {
        let mut app = make_app();
        app.form.focused = Field::Mode;
        app.form.mode_idx = MODES.len() - 1;
        cycle_right(&mut app);
        assert_eq!(app.form.mode_idx, 0);
    }

    #[test]
    fn cycle_left_on_non_cycle_field_does_nothing() {
        let mut app = make_app();
        app.form.focused = Field::Callsign;
        let before = app.form.band_idx;
        cycle_left(&mut app);
        assert_eq!(app.form.band_idx, before);
    }

    #[test]
    fn cycle_right_on_non_cycle_field_does_nothing() {
        let mut app = make_app();
        app.form.focused = Field::Callsign;
        let before = app.form.mode_idx;
        cycle_right(&mut app);
        assert_eq!(app.form.mode_idx, before);
    }

    #[test]
    fn handle_search_key_esc_clears_and_unfocuses() {
        let mut app = make_app();
        app.search_focused = true;
        app.search_text = "K7".to_string();
        app.qso_selected = Some(0);
        handle_search_key(&mut app, make_key(KeyCode::Esc));
        assert!(app.search_text.is_empty());
        assert!(!app.search_focused);
        assert!(app.qso_selected.is_none());
    }

    #[test]
    fn handle_search_key_backspace_pops_char() {
        let mut app = make_app();
        app.search_focused = true;
        app.search_text = "K7A".to_string();
        app.search_cursor = 3;
        handle_search_key(&mut app, make_key(KeyCode::Backspace));
        assert_eq!(app.search_text, "K7");
        assert!(app.qso_selected.is_none());
    }

    #[test]
    fn handle_search_key_char_appends() {
        let mut app = make_app();
        app.search_focused = true;
        handle_search_key(&mut app, make_key(KeyCode::Char('K')));
        assert_eq!(app.search_text, "K");
    }

    #[test]
    fn handle_search_key_ctrl_char_ignored() {
        let mut app = make_app();
        app.search_focused = true;
        handle_search_key(
            &mut app,
            make_key_with_mod(KeyCode::Char('c'), KeyModifiers::CONTROL),
        );
        assert!(app.search_text.is_empty());
    }

    #[test]
    fn handle_search_key_tab_unfocuses() {
        let mut app = make_app();
        app.search_focused = true;
        handle_search_key(&mut app, make_key(KeyCode::Tab));
        assert!(!app.search_focused);
    }

    #[test]
    fn handle_search_key_enter_enters_list_when_results_exist() {
        let mut app = make_app();
        app.search_focused = true;
        app.recent_qsos.push(make_qso("1", "K7ABC"));
        handle_search_key(&mut app, make_key(KeyCode::Enter));
        assert!(!app.search_focused);
        assert!(app.qso_list_focused);
        assert_eq!(app.qso_selected, Some(0));
    }

    #[test]
    fn handle_search_key_enter_no_results_stays_unfocused() {
        let mut app = make_app();
        app.search_focused = true;
        app.search_text = "zzzz".to_string();
        handle_search_key(&mut app, make_key(KeyCode::Enter));
        assert!(!app.qso_list_focused);
    }

    #[test]
    fn handle_search_key_down_enters_list() {
        let mut app = make_app();
        app.search_focused = true;
        app.recent_qsos.push(make_qso("1", "K7ABC"));
        handle_search_key(&mut app, make_key(KeyCode::Down));
        assert!(app.qso_list_focused);
    }

    #[test]
    fn handle_search_key_f3_enters_list() {
        let mut app = make_app();
        app.search_focused = true;
        app.recent_qsos.push(make_qso("1", "K7ABC"));
        handle_search_key(&mut app, make_key(KeyCode::F(3)));
        assert!(!app.search_focused);
    }

    #[test]
    fn handle_qso_list_key_esc_unfocuses() {
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        app.qso_list_focused = true;
        app.qso_selected = Some(1);
        handle_qso_list_key(&mut app, make_key(KeyCode::Esc), &lookup_tx);
        assert!(!app.qso_list_focused);
        assert!(app.qso_selected.is_none());
    }

    #[test]
    fn handle_qso_list_key_f3_unfocuses() {
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        app.qso_list_focused = true;
        handle_qso_list_key(&mut app, make_key(KeyCode::F(3)), &lookup_tx);
        assert!(!app.qso_list_focused);
    }

    #[test]
    fn handle_qso_list_key_up_decrements_selection() {
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        app.recent_qsos.push(make_qso("1", "K7ABC"));
        app.recent_qsos.push(make_qso("2", "W1XYZ"));
        app.qso_list_focused = true;
        app.qso_selected = Some(1);
        handle_qso_list_key(&mut app, make_key(KeyCode::Up), &lookup_tx);
        assert_eq!(app.qso_selected, Some(0));
    }

    #[test]
    fn handle_qso_list_key_up_at_zero_stays_at_zero() {
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        app.recent_qsos.push(make_qso("1", "K7ABC"));
        app.qso_list_focused = true;
        app.qso_selected = Some(0);
        handle_qso_list_key(&mut app, make_key(KeyCode::Up), &lookup_tx);
        assert_eq!(app.qso_selected, Some(0));
    }

    #[test]
    fn handle_qso_list_key_down_increments_selection() {
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        app.recent_qsos.push(make_qso("1", "K7ABC"));
        app.recent_qsos.push(make_qso("2", "W1XYZ"));
        app.qso_list_focused = true;
        app.qso_selected = Some(0);
        handle_qso_list_key(&mut app, make_key(KeyCode::Down), &lookup_tx);
        assert_eq!(app.qso_selected, Some(1));
    }

    #[test]
    fn handle_qso_list_key_down_clamps_at_max() {
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        app.recent_qsos.push(make_qso("1", "K7ABC"));
        app.qso_list_focused = true;
        app.qso_selected = Some(0);
        handle_qso_list_key(&mut app, make_key(KeyCode::Down), &lookup_tx);
        assert_eq!(app.qso_selected, Some(0));
    }

    #[test]
    fn handle_qso_list_key_delete_sets_confirm_view() {
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        app.recent_qsos.push(make_qso("del-1", "K7ABC"));
        app.qso_list_focused = true;
        app.qso_selected = Some(0);
        handle_qso_list_key(&mut app, make_key(KeyCode::Delete), &lookup_tx);
        assert!(matches!(app.view, View::ConfirmDeleteQso));
        assert_eq!(app.delete_candidate_id, Some("del-1".to_string()));
    }

    #[test]
    fn handle_qso_list_key_d_sets_confirm_view() {
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        app.recent_qsos.push(make_qso("del-2", "W1XYZ"));
        app.qso_list_focused = true;
        app.qso_selected = Some(0);
        handle_qso_list_key(&mut app, make_key(KeyCode::Char('d')), &lookup_tx);
        assert!(matches!(app.view, View::ConfirmDeleteQso));
    }

    #[test]
    fn handle_qso_list_key_enter_no_selection_unfocuses() {
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        app.qso_list_focused = true;
        app.qso_selected = None;
        handle_qso_list_key(&mut app, make_key(KeyCode::Enter), &lookup_tx);
        assert!(!app.qso_list_focused);
    }

    #[test]
    fn load_qso_into_form_populates_fields() {
        use qsoripper_core::proto::qsoripper::domain::QsoRecord;
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        let qso = RecentQso {
            local_id: "q1".to_string(),
            date: "2026-07-08".to_string(),
            utc: "14:32".to_string(),
            callsign: "K7ABC".to_string(),
            band: "40M".to_string(),
            mode: "CW".to_string(),
            rst_sent: "599".to_string(),
            rst_rcvd: "599".to_string(),
            country: None,
            grid: None,
            name: Some("John".to_string()),
            source_record: QsoRecord {
                local_id: "q1".to_string(),
                worked_callsign: "K7ABC".to_string(),
                comment: Some("field day".to_string()),
                notes: Some("loud signal".to_string()),
                ..Default::default()
            },
        };
        app.recent_qsos.push(qso);
        load_qso_into_form(&mut app, "q1", &lookup_tx);
        assert_eq!(app.form.callsign, "K7ABC");
        assert_eq!(app.form.band_str(), "40M");
        assert_eq!(app.form.mode_str(), "CW");
        assert_eq!(app.form.rst_sent, "599");
        assert_eq!(app.editing_local_id, Some("q1".to_string()));
        assert!(!app.qso_list_focused);
        // Bug #209: non-visible fields must now be loaded from source_record.
        assert_eq!(app.form.comment, "field day");
        assert_eq!(app.form.notes, "loud signal");
    }

    #[test]
    fn load_qso_into_form_unknown_id_does_nothing() {
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        load_qso_into_form(&mut app, "nonexistent", &lookup_tx);
        assert!(app.editing_local_id.is_none());
        assert!(app.form.callsign.is_empty());
    }

    #[test]
    fn load_qso_into_form_switches_from_advanced_to_log_entry() {
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        app.view = View::Advanced;
        app.recent_qsos.push(make_qso("q1", "W1ABC"));
        load_qso_into_form(&mut app, "q1", &lookup_tx);
        assert!(matches!(app.view, View::LogEntry));
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "regression test asserts the advanced-card field mapping surface"
    )]
    fn load_qso_into_form_populates_advanced_fields_from_source() {
        use qsoripper_core::proto::qsoripper::domain::{QslStatus, QsoRecord, StationSnapshot};
        let (lookup_tx, _rx) = make_watch();
        let mut app = make_app();
        let qso = RecentQso {
            local_id: "adv1".to_string(),
            date: "2026-07-08".to_string(),
            utc: "09:15".to_string(),
            callsign: "W1AW".to_string(),
            band: "20M".to_string(),
            mode: "CW".to_string(),
            rst_sent: "599".to_string(),
            rst_rcvd: "599".to_string(),
            country: Some("United States".to_string()),
            grid: Some("FN31pr".to_string()),
            name: Some("Hiram".to_string()),
            source_record: QsoRecord {
                local_id: "adv1".to_string(),
                qrz_logid: Some("log-9".to_string()),
                qrz_bookid: Some("book-2".to_string()),
                station_callsign: "N7STA".to_string(),
                worked_callsign: "W1AW".to_string(),
                qsl_sent_status: i32::from(QslStatus::Yes),
                qsl_received_status: i32::from(QslStatus::Requested),
                lotw_sent: Some(true),
                lotw_received: Some(false),
                eqsl_sent: Some(true),
                eqsl_received: Some(false),
                tx_power: Some("100W".to_string()),
                contest_id: Some("CQWW".to_string()),
                serial_sent: Some("001".to_string()),
                serial_received: Some("042".to_string()),
                exchange_sent: Some("5NN CT".to_string()),
                exchange_received: Some("5NN NY".to_string()),
                prop_mode: Some("ES".to_string()),
                sat_name: Some("AO-7".to_string()),
                sat_mode: Some("V/U".to_string()),
                worked_iota: Some("EU-005".to_string()),
                worked_arrl_section: Some("CT".to_string()),
                worked_state: Some("CT".to_string()),
                worked_county: Some("Hartford".to_string()),
                worked_operator_callsign: Some("W1OP".to_string()),
                skcc: Some("12345".to_string()),
                station_snapshot: Some(StationSnapshot {
                    profile_name: Some("Home".to_string()),
                    station_callsign: "N7STA".to_string(),
                    operator_callsign: Some("N7OP".to_string()),
                    operator_name: Some("Station Op".to_string()),
                    grid: Some("CN87".to_string()),
                    county: Some("King".to_string()),
                    state: Some("WA".to_string()),
                    country: Some("United States".to_string()),
                    dxcc: Some(291),
                    cq_zone: Some(3),
                    itu_zone: Some(6),
                    latitude: Some(47.6),
                    longitude: Some(-122.3),
                    arrl_section: Some("WWA".to_string()),
                    altitude_meters: None,
                    gridsquare_ext: None,
                    activity_location: None,
                }),
                comment: Some("solid copy".to_string()),
                notes: Some("first QSO with W1AW".to_string()),
                cw_decode_rx_wpm: Some(21),
                cw_decode_transcript: Some("CQ TEST W1AW".to_string()),
                ..Default::default()
            },
        };
        app.recent_qsos.push(qso);
        load_qso_into_form(&mut app, "adv1", &lookup_tx);
        assert_eq!(app.form.local_id, "adv1");
        assert_eq!(app.form.station_callsign, "N7STA");
        assert_eq!(app.form.qsl_sent_status, "Y");
        assert_eq!(app.form.qsl_received_status, "R");
        assert_eq!(app.form.lotw_sent, "Y");
        assert_eq!(app.form.lotw_received, "N");
        assert_eq!(app.form.eqsl_sent, "Y");
        assert_eq!(app.form.eqsl_received, "N");
        assert_eq!(app.form.qrz_log_id, "log-9");
        assert_eq!(app.form.qrz_book_id, "book-2");
        assert_eq!(app.form.tx_power, "100W");
        assert_eq!(app.form.contest_id, "CQWW");
        assert_eq!(app.form.serial_sent, "001");
        assert_eq!(app.form.serial_rcvd, "042");
        assert_eq!(app.form.exchange_sent, "5NN CT");
        assert_eq!(app.form.exchange_rcvd, "5NN NY");
        assert_eq!(app.form.prop_mode, "ES");
        assert_eq!(app.form.sat_name, "AO-7");
        assert_eq!(app.form.sat_mode, "V/U");
        assert_eq!(app.form.iota, "EU-005");
        assert_eq!(app.form.arrl_section, "CT");
        assert_eq!(app.form.worked_state, "CT");
        assert_eq!(app.form.worked_county, "Hartford");
        assert_eq!(app.form.worked_operator_callsign, "W1OP");
        assert_eq!(app.form.skcc, "12345");
        assert_eq!(app.form.snapshot_profile_name, "Home");
        assert_eq!(app.form.snapshot_station_callsign, "N7STA");
        assert_eq!(app.form.snapshot_operator_callsign, "N7OP");
        assert_eq!(app.form.snapshot_grid, "CN87");
        assert_eq!(app.form.snapshot_dxcc, "291");
        assert_eq!(app.form.snapshot_cq_zone, "3");
        assert_eq!(app.form.snapshot_itu_zone, "6");
        assert_eq!(app.form.snapshot_latitude, "47.6");
        assert_eq!(app.form.snapshot_longitude, "-122.3");
        assert_eq!(app.form.cw_decode_rx_wpm, "21");
        assert_eq!(app.form.cw_decode_transcript, "CQ TEST W1AW");
        assert_eq!(app.form.comment, "solid copy");
        assert_eq!(app.form.notes, "first QSO with W1AW");
    }

    #[tokio::test]
    async fn handle_event_tick_updates_utc() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        let original_utc = app.utc_now.clone();
        handle_event(
            &mut app,
            AppEvent::Tick,
            &tx,
            &lookup_tx,
            &rig_tx,
            "http://localhost:50051",
        );
        assert_ne!(app.utc_now, "");
        let _ = original_utc;
    }

    #[tokio::test]
    async fn handle_event_space_weather_updates() {
        use crate::app::SpaceWeatherInfo;
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        let sw = SpaceWeatherInfo {
            k_index: Some(2.0),
            solar_flux: Some(130.0),
            sunspot_number: Some(50),
        };
        handle_event(
            &mut app,
            AppEvent::SpaceWeather(Some(sw)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.space_weather.is_some());
    }

    #[tokio::test]
    async fn lookup_does_not_change_a_historical_qso_during_edit() {
        let mut app = make_app();
        app.form.callsign = "K7ABC".into();
        app.editing_local_id = Some("existing".into());
        let info = app::CallsignInfo {
            callsign: "K7ABC".into(),
            name: Some("Alice".into()),
            qth: None,
            grid: None,
            country: None,
            cq_zone: None,
            dxcc: None,
        };

        apply_lookup_result(&mut app, Some(info));

        assert!(app.form.worked_name.is_empty());
        assert!(app.lookup_result.is_some());
    }

    #[tokio::test]
    async fn handle_event_lookup_result_populates_empty_qth() {
        use crate::app::CallsignInfo;
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.callsign = "K7ABC".to_string();
        let info = CallsignInfo {
            callsign: "K7ABC".to_string(),
            name: Some("John".to_string()),
            qth: Some("Seattle".to_string()),
            grid: None,
            country: None,
            cq_zone: None,
            dxcc: None,
        };
        handle_event(
            &mut app,
            AppEvent::LookupResult {
                generation: 0,
                callsign: "K7ABC".into(),
                result: Ok(Some(info)),
            },
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.qth, "Seattle");
        assert_eq!(app.form.worked_name, "John");
    }

    #[tokio::test]
    async fn handle_event_lookup_result_does_not_override_filled_qth() {
        use crate::app::CallsignInfo;
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.callsign = "K7ABC".to_string();
        app.form.qth = "Portland".to_string();
        let info = CallsignInfo {
            callsign: "K7ABC".to_string(),
            name: None,
            qth: Some("Seattle".to_string()),
            grid: None,
            country: None,
            cq_zone: None,
            dxcc: None,
        };
        handle_event(
            &mut app,
            AppEvent::LookupResult {
                generation: 0,
                callsign: "K7ABC".into(),
                result: Ok(Some(info)),
            },
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.qth, "Portland");
    }

    #[tokio::test]
    async fn handle_event_stale_lookup_result_discarded() {
        use crate::app::CallsignInfo;
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        // User has already typed a new callsign while the old lookup was in-flight.
        app.form.callsign = "W1XYZ".to_string();
        let stale_info = CallsignInfo {
            callsign: "K7ABC".to_string(),
            name: Some("Stale Name".to_string()),
            qth: Some("Stale City".to_string()),
            grid: None,
            country: None,
            cq_zone: None,
            dxcc: None,
        };
        handle_event(
            &mut app,
            AppEvent::LookupResult {
                generation: 0,
                callsign: "K7ABC".into(),
                result: Ok(Some(stale_info)),
            },
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        // Stale result must be discarded.
        assert!(app.lookup_result.is_none());
        assert!(app.form.qth.is_empty());
        assert!(app.form.worked_name.is_empty());
    }

    #[tokio::test]
    async fn handle_event_lookup_result_matches_case_insensitive() {
        use crate::app::CallsignInfo;
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        // User typed lowercase, lookup returns uppercase.
        app.form.callsign = "k7abc".to_string();
        let info = CallsignInfo {
            callsign: "K7ABC".to_string(),
            name: Some("John".to_string()),
            qth: Some("Seattle".to_string()),
            grid: None,
            country: None,
            cq_zone: None,
            dxcc: None,
        };
        handle_event(
            &mut app,
            AppEvent::LookupResult {
                generation: 0,
                callsign: "K7ABC".into(),
                result: Ok(Some(info)),
            },
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.lookup_result.is_some());
        assert_eq!(app.form.qth, "Seattle");
    }

    #[tokio::test]
    async fn handle_event_lookup_result_none_clears_result() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_event(
            &mut app,
            AppEvent::LookupResult {
                generation: 0,
                callsign: String::new(),
                result: Ok(None),
            },
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.lookup_result.is_none());
    }

    #[tokio::test]
    async fn handle_event_qso_log_failed_sets_error() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_event(
            &mut app,
            AppEvent::QsoLogFailed("timeout".to_string()),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        let msg = app.status_message.as_ref().unwrap();
        assert!(msg.is_error);
        assert!(msg.text.contains("timeout"));
    }

    #[tokio::test]
    async fn handle_event_qso_update_failed_sets_error() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_event(
            &mut app,
            AppEvent::QsoUpdateFailed("server error".to_string()),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        let msg = app.status_message.as_ref().unwrap();
        assert!(msg.is_error);
    }

    #[tokio::test]
    async fn handle_event_qso_delete_failed_sets_error() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_event(
            &mut app,
            AppEvent::QsoDeleteFailed,
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        let msg = app.status_message.as_ref().unwrap();
        assert!(msg.is_error);
        assert!(matches!(app.view, View::LogEntry));
        assert!(app.delete_candidate_id.is_none());
    }

    #[tokio::test]
    async fn refresh_cancels_delete_if_the_reviewed_qso_changes_or_disappears() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup, _lookup_rx) = make_watch();
        let (rig, _rig_rx) = make_rig_watch();
        for rows in [vec![make_qso("id", "K7NEW")], vec![]] {
            let mut app = make_app();
            app.recent_qsos = vec![make_qso("id", "K7OLD")];
            app.qso_list_focused = true;
            app.qso_selected = Some(0);
            handle_qso_list_key(&mut app, make_key(KeyCode::Delete), &lookup);
            handle_event(
                &mut app,
                AppEvent::RecentQsos(vec![make_qso("2", "K7XYZ"), make_qso("id", "K7OLD")]),
                &tx,
                &lookup,
                &rig,
                "",
            );
            assert_eq!(app.delete_candidate_id.as_deref(), Some("id"));
            handle_event(&mut app, AppEvent::RecentQsos(rows), &tx, &lookup, &rig, "");
            assert!(app.delete_candidate_id.is_none());
            assert!(matches!(app.view, View::LogEntry));
            assert!(app
                .status_message
                .as_ref()
                .unwrap()
                .text
                .contains("Delete canceled"));
        }
    }

    #[tokio::test]
    async fn completing_a_new_save_preserves_a_newly_loaded_edit() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.callsign = "K1FIRST".to_string();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        spawn_log_qso(&mut app, &tx, &channel);

        app.form.callsign = "K1EDIT".to_string();
        app.editing_local_id = Some("existing-qso".to_string());
        handle_event(
            &mut app,
            AppEvent::QsoLogged("new-qso".to_string()),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );

        assert_eq!(app.form.callsign, "K1EDIT");
        assert_eq!(app.editing_local_id.as_deref(), Some("existing-qso"));
    }

    #[tokio::test]
    async fn background_lookup_does_not_keep_a_submitted_draft_open() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let mut app = make_app();
        app.form.callsign = "K1FIRST".into();
        spawn_log_qso(&mut app, &tx, &channel);
        apply_lookup_result(
            &mut app,
            Some(app::CallsignInfo {
                callsign: "K1FIRST".into(),
                name: Some("Alice".into()),
                qth: None,
                grid: None,
                country: None,
                cq_zone: None,
                dxcc: None,
            }),
        );

        handle_event(
            &mut app,
            AppEvent::QsoLogged("q1".into()),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );

        assert!(app.form.callsign.is_empty());
    }

    #[tokio::test]
    async fn completion_preserves_input_typed_during_a_save() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let mut app = make_app();
        app.form.callsign = "K1FIRST".into();
        app.form.field_cursor = app.form.callsign.len();
        spawn_log_qso(&mut app, &tx, &channel);

        handle_key(
            &mut app,
            make_key(KeyCode::Char('X')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_event(
            &mut app,
            AppEvent::QsoLogged("q1".into()),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );

        assert_eq!(app.form.callsign, "K1FIRSTX");
        assert!(app.pending_save.is_none());
    }

    #[tokio::test]
    async fn repeated_save_is_rejected_while_first_is_pending() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let mut app = make_app();
        app.form.callsign = "K1FIRST".to_string();

        spawn_log_qso(&mut app, &tx, &channel);
        spawn_log_qso(&mut app, &tx, &channel);

        assert!(app.pending_save.is_some());
        assert!(app.status_message.as_ref().unwrap().is_error);
        assert_eq!(app.form.callsign, "K1FIRST");
    }

    #[tokio::test]
    async fn save_completion_preserves_a_restarted_identical_draft() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let mut app = make_app();
        app.form.callsign = "K1FIRST".to_string();
        spawn_log_qso(&mut app, &tx, &channel);
        app.draft_generation += 1;

        handle_event(
            &mut app,
            AppEvent::QsoLogged("q1".into()),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );

        assert_eq!(app.form.callsign, "K1FIRST");
        assert!(app.pending_save.is_none());
    }

    #[tokio::test]
    async fn handle_event_qso_logged_resets_form() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.callsign = "K7ABC".to_string();
        app.pending_save = Some((app.form.clone(), None, app.draft_generation));
        handle_event(
            &mut app,
            AppEvent::QsoLogged("local-id-1".to_string()),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.form.callsign.is_empty());
        assert!(app.status_message.is_some());
        assert!(!app.status_message.as_ref().unwrap().is_error);
    }

    #[tokio::test]
    async fn handle_event_qso_updated_clears_editing_id() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.editing_local_id = Some("q1".to_string());
        app.pending_save = Some((
            app.form.clone(),
            app.editing_local_id.clone(),
            app.draft_generation,
        ));
        handle_event(
            &mut app,
            AppEvent::QsoUpdateCommitted {
                submitted: Box::new(qsoripper_core::proto::qsoripper::domain::QsoRecord::default()),
                stored: Box::new(qsoripper_core::proto::qsoripper::domain::QsoRecord {
                    worked_callsign: "K7ABC".into(),
                    ..Default::default()
                }),
            },
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.editing_local_id.is_none());
        assert!(app.status_message.is_some());
    }

    #[tokio::test]
    async fn handle_event_qso_deleted_clears_state() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.delete_candidate_id = Some("q1".to_string());
        app.view = View::ConfirmDeleteQso;
        handle_event(
            &mut app,
            AppEvent::QsoDeleted("q1".to_string()),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.delete_candidate_id.is_none());
        assert!(matches!(app.view, View::LogEntry));
        assert!(app.status_message.is_some());
    }

    #[tokio::test]
    async fn handle_event_recent_qsos_clamps_selection() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.qso_selected = Some(5);
        let qsos = vec![make_qso("1", "K7ABC"), make_qso("2", "W1XYZ")];
        handle_event(
            &mut app,
            AppEvent::RecentQsos(qsos),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.qso_selected, Some(1));
    }

    #[tokio::test]
    async fn handle_event_recent_qsos_selection_cleared_when_empty() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.qso_selected = Some(2);
        handle_event(
            &mut app,
            AppEvent::RecentQsos(vec![]),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.qso_selected.is_none());
    }

    #[tokio::test]
    async fn external_refresh_preserves_selection_and_edit_draft() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.recent_qsos = vec![make_qso("1", "K1FIRST"), make_qso("2", "K1SECOND")];
        app.qso_selected = Some(1);
        app.form.callsign = "K1DRAFT".into();
        app.form.comment = "unsaved edit".into();
        app.editing_local_id = Some("2".into());
        app.editing_source_record = Some(app.recent_qsos[1].source_record.clone());
        let original = app.editing_source_record.clone();
        let mut remote = make_qso("2", "K1SECOND");
        remote.source_record.comment = Some("external edit".into());
        handle_event(
            &mut app,
            AppEvent::RecentQsos(vec![
                make_qso("3", "K1NEW"),
                make_qso("1", "K1FIRST"),
                remote,
            ]),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.qso_selected, Some(2));
        assert_eq!(app.form.callsign, "K1DRAFT");
        assert_eq!(app.form.comment, "unsaved edit");
        assert_eq!(app.editing_source_record, original);
    }

    #[tokio::test]
    async fn refresh_requests_do_not_overlap_and_later_request_is_not_lost() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let channel = grpc::create_channel("http://127.0.0.1:1").unwrap();
        let mut app = make_app();
        refresh_recent_qsos(&mut app, &tx, &channel);
        assert!(app.refresh_inflight);
        refresh_recent_qsos(&mut app, &tx, &channel);
        assert!(app.refresh_again);
        complete_refresh(&mut app, &tx, &channel);
        assert!(app.refresh_inflight);
        assert!(!app.refresh_again);
    }

    #[tokio::test]
    async fn handle_event_qso_name_enriched_updates_name() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.callsign = "K7ABC".into();
        app.editing_local_id = Some("q1".into());
        app.recent_qsos.push(make_qso("q1", "K7ABC"));
        handle_event(
            &mut app,
            name_lookup("K7ABC", "John Smith"),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.recent_qsos[0].name, Some("John Smith".to_string()));
    }

    #[tokio::test]
    async fn old_callsign_lookup_does_not_enrich_a_refreshed_qso() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.callsign = "K1OLD".into();
        app.editing_local_id = Some("q1".into());
        app.recent_qsos.push(make_qso("q1", "K1OLD"));
        handle_event(
            &mut app,
            AppEvent::RecentQsos(vec![make_qso("q1", "K1NEW")]),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_event(
            &mut app,
            name_lookup("K1OLD", "Wrong name"),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.recent_qsos.first().unwrap().name.is_none());
    }

    #[tokio::test]
    async fn trash_is_accessible_without_active_rows_and_does_not_change_the_draft() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup, _lookup_rx) = make_watch();
        let (rig, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.callsign = "K1DRAFT".into();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        let press = |app: &mut App, key| handle_key(app, key, &tx, &lookup, &rig, "");
        press(
            &mut app,
            KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL),
        );
        terminal.draw(|f| ui::render_ui(&app, f)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert!(text.contains("Loading trash"));
        assert!(!text.contains("R Restore"));
        assert!(!text.contains("P Purge"));
        for code in [
            KeyCode::Delete,
            KeyCode::Char('d'),
            KeyCode::Char('p'),
            KeyCode::F(10),
            KeyCode::Esc,
        ] {
            press(&mut app, make_key(code));
        }
        assert!(matches!(app.view, View::LogEntry));
        assert_eq!(app.form.callsign, "K1DRAFT");
        assert!(app.pending_create.is_none());
    }

    #[tokio::test]
    async fn loading_same_callsign_cancels_previous_lookup_and_ignores_late_reply() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, mut lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.callsign = "K1TEST".into();
        request_lookup(&mut app, &lookup_tx);
        let previous = app.lookup_generation;
        assert!(app.lookup_pending);
        app.recent_qsos.push(make_qso("q1", "K1TEST"));
        load_qso_into_form(&mut app, "q1", &lookup_tx);
        assert!(lookup_rx.borrow_and_update().is_none());
        assert!(!app.lookup_pending);
        app.view = View::Advanced;
        handle_key(
            &mut app,
            make_key_with_mod(KeyCode::Char('l'), KeyModifiers::CONTROL),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.lookup_pending);
        let mut result = name_lookup("K1TEST", "Old response");
        if let AppEvent::LookupResult { generation, .. } = &mut result {
            *generation = previous;
        }
        handle_event(&mut app, result, &tx, &lookup_tx, &rig_tx, "");
        assert!(app.lookup_result.is_none());
        assert!(app.lookup_pending);
        let mut result = name_lookup("K1TEST", "Current response");
        if let AppEvent::LookupResult { generation, .. } = &mut result {
            *generation = app.lookup_generation;
        }
        handle_event(&mut app, result, &tx, &lookup_tx, &rig_tx, "");
        assert_eq!(
            app.lookup_result.as_ref().unwrap().name.as_deref(),
            Some("Current response")
        );
        assert!(app.form.worked_name.is_empty());
        assert!(!app.lookup_pending);
    }

    #[tokio::test]
    async fn historical_lookup_requires_a_command_or_a_callsign_edit() {
        let (tx, mut rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, mut lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_event(
            &mut app,
            AppEvent::RecentQsos(vec![make_qso("q1", "K1TEST")]),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        tokio::task::yield_now().await;
        assert!(rx.try_recv().is_err());
        assert!(!lookup_rx.has_changed().unwrap());
        load_qso_into_form(&mut app, "q1", &lookup_tx);
        assert!(!lookup_rx.has_changed().unwrap());
        let lookup = make_key_with_mod(KeyCode::Char('l'), KeyModifiers::CONTROL);
        handle_key(&mut app, lookup, &tx, &lookup_tx, &rig_tx, "");
        assert!(lookup_rx.has_changed().unwrap());
        assert_eq!(
            lookup_rx.borrow_and_update().as_ref().unwrap().callsign,
            "K1TEST"
        );
        handle_key(&mut app, lookup, &tx, &lookup_tx, &rig_tx, "");
        assert!(!lookup_rx.has_changed().unwrap());
        app.form.field_selected = false;
        handle_key(
            &mut app,
            make_key(KeyCode::End),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        handle_key(
            &mut app,
            make_key(KeyCode::Delete),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(!lookup_rx.has_changed().unwrap());
        handle_key(
            &mut app,
            make_key(KeyCode::Char('x')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(
            lookup_rx.borrow_and_update().as_ref().unwrap().callsign,
            "K1TESTX"
        );
    }

    #[test]
    fn search_cursor_edits_at_unicode_boundaries() {
        let mut app = make_app();
        app.search_text = "A雪B".into();
        app.search_cursor = 3;
        handle_search_key(&mut app, make_key(KeyCode::Left));
        handle_search_key(&mut app, make_key(KeyCode::Backspace));
        assert_eq!(app.search_text, "AB");
        handle_search_key(&mut app, make_key(KeyCode::Char('7')));
        assert_eq!(app.search_text, "A7B");
        handle_search_key(&mut app, make_key(KeyCode::Home));
        handle_search_key(&mut app, make_key(KeyCode::Delete));
        assert_eq!(app.search_text, "7B");
    }

    #[tokio::test]
    async fn handle_key_ctrl_q_stops_app() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_key(
            &mut app,
            make_key_with_mod(KeyCode::Char('q'), KeyModifiers::CONTROL),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(!app.running);
    }

    #[tokio::test]
    async fn handle_key_f1_shows_help() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_key(
            &mut app,
            make_key(KeyCode::F(1)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(matches!(app.view, View::Help));
    }

    #[tokio::test]
    async fn handle_key_escape_in_help_returns_to_log_entry() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.view = View::Help;
        handle_key(
            &mut app,
            make_key(KeyCode::Esc),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(matches!(app.view, View::LogEntry));
    }

    #[tokio::test]
    async fn handle_key_f2_toggles_advanced_view() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_key(
            &mut app,
            make_key(KeyCode::F(2)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(matches!(app.view, View::Advanced));
        handle_key(
            &mut app,
            make_key(KeyCode::F(2)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(matches!(app.view, View::LogEntry));
    }

    #[tokio::test]
    async fn handle_key_f3_focuses_qso_list() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.recent_qsos.push(make_qso("1", "K7ABC"));
        handle_key(
            &mut app,
            make_key(KeyCode::F(3)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.qso_list_focused);
        assert_eq!(app.qso_selected, Some(0));
    }

    #[tokio::test]
    async fn handle_key_f4_focuses_search() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_key(
            &mut app,
            make_key(KeyCode::F(4)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.search_focused);
        assert!(!app.qso_list_focused);
    }

    #[tokio::test]
    async fn handle_key_f7_resets_qso_start_time() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_key(
            &mut app,
            make_key(KeyCode::F(7)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.qso_timer_active);
        assert!(app.status_message.is_some());
    }

    #[tokio::test]
    async fn handle_key_esc_clears_form_in_log_entry() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.callsign = "K7ABC".to_string();
        handle_key(
            &mut app,
            make_key(KeyCode::Esc),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.form.callsign.is_empty());
    }

    #[tokio::test]
    async fn first_callsign_input_refreshes_automatic_timestamp() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.date = "2020-01-02".to_string();
        app.form.time = "99:99".to_string();

        handle_key(
            &mut app,
            make_key(KeyCode::Char('K')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );

        assert_eq!(app.form.callsign, "K");
        assert_ne!(app.form.date, "2020-01-02");
        assert_ne!(app.form.time, "99:99");
    }

    #[tokio::test]
    async fn replacing_selected_callsign_refreshes_automatic_timestamp() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.callsign = "OLD".to_string();
        app.form.date = "2020-01-02".to_string();
        app.form.time = "99:99".to_string();
        app.form.field_selected = true;

        handle_key(
            &mut app,
            make_key(KeyCode::Char('K')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );

        assert_eq!(app.form.callsign, "K");
        assert_ne!(app.form.date, "2020-01-02");
        assert_ne!(app.form.time, "99:99");
    }

    #[tokio::test]
    async fn handle_key_esc_in_advanced_returns_to_log_entry() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.view = View::Advanced;
        handle_key(
            &mut app,
            make_key(KeyCode::Esc),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(matches!(app.view, View::LogEntry));
    }

    #[tokio::test]
    async fn handle_key_end_deselects_field() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.field_selected = true;
        handle_key(
            &mut app,
            make_key(KeyCode::End),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(!app.form.field_selected);
    }

    #[tokio::test]
    async fn handle_key_tab_advances_field() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_key(
            &mut app,
            make_key(KeyCode::Tab),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.focused, Field::Band);
    }

    #[tokio::test]
    async fn handle_key_backtab_goes_to_prev_field() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_key(
            &mut app,
            make_key(KeyCode::BackTab),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_ne!(app.form.focused, Field::Callsign);
    }

    #[tokio::test]
    async fn handle_key_left_cycles_band() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.focused = Field::Band;
        let before = app.form.band_idx;
        handle_key(
            &mut app,
            make_key(KeyCode::Left),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_ne!(app.form.band_idx, before);
    }

    #[tokio::test]
    async fn handle_key_right_cycles_band() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.focused = Field::Band;
        let before = app.form.band_idx;
        handle_key(
            &mut app,
            make_key(KeyCode::Right),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_ne!(app.form.band_idx, before);
    }

    #[tokio::test]
    async fn handle_key_char_appends_to_callsign_uppercase() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.focused = Field::Callsign;
        handle_key(
            &mut app,
            make_key(KeyCode::Char('k')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.callsign, "K");
    }

    #[tokio::test]
    async fn handle_key_char_appends_to_comment_lowercase() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.focused = Field::Comment;
        handle_key(
            &mut app,
            make_key(KeyCode::Char('x')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.comment, "x");
    }

    #[tokio::test]
    async fn handle_key_char_with_field_selected_clears_first() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.focused = Field::Comment;
        app.form.comment = "old".to_string();
        app.form.field_selected = true;
        handle_key(
            &mut app,
            make_key(KeyCode::Char('x')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.comment, "x");
    }

    #[tokio::test]
    async fn handle_key_backspace_pops_callsign_char() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.focused = Field::Callsign;
        app.form.callsign = "K7A".to_string();
        app.form.field_cursor = app.form.focused_text_len();
        handle_key(
            &mut app,
            make_key(KeyCode::Backspace),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.callsign, "K7");
    }

    #[tokio::test]
    async fn handle_key_backspace_with_field_selected_clears_field() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.focused = Field::Comment;
        app.form.comment = "hello".to_string();
        app.form.field_selected = true;
        handle_key(
            &mut app,
            make_key(KeyCode::Backspace),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.form.comment.is_empty());
        assert!(!app.form.field_selected);
    }

    #[tokio::test]
    async fn handle_key_alt_char_jumps_to_field() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        handle_key(
            &mut app,
            make_key_with_mod(KeyCode::Char('f'), KeyModifiers::ALT),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.focused, Field::FrequencyMhz);
    }

    #[tokio::test]
    async fn handle_key_confirm_delete_n_cancels() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.view = View::ConfirmDeleteQso;
        app.delete_candidate_id = Some("q1".to_string());
        handle_key(
            &mut app,
            make_key(KeyCode::Char('n')),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.delete_candidate_id.is_none());
        assert!(matches!(app.view, View::LogEntry));
    }

    #[tokio::test]
    async fn handle_key_f5_in_advanced_switches_tab() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.view = View::Advanced;
        use crate::form::AdvancedTab;
        assert_eq!(app.form.advanced_tab, AdvancedTab::Core);
        handle_key(
            &mut app,
            make_key(KeyCode::F(5)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.advanced_tab, AdvancedTab::Lookup);
    }

    #[tokio::test]
    async fn handle_key_ctrl_tab_in_advanced_switches_tab_when_terminal_sends_it() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.view = View::Advanced;
        use crate::form::AdvancedTab;
        assert_eq!(app.form.advanced_tab, AdvancedTab::Core);
        handle_key(
            &mut app,
            make_key_with_mod(KeyCode::Tab, KeyModifiers::CONTROL),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert_eq!(app.form.advanced_tab, AdvancedTab::Lookup);
    }

    #[tokio::test]
    async fn handle_key_f6_in_advanced_switches_tab_back() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.view = View::Advanced;
        handle_key(
            &mut app,
            make_key(KeyCode::F(6)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        use crate::form::AdvancedTab;
        assert_eq!(app.form.advanced_tab, AdvancedTab::Metadata);
    }

    #[tokio::test]
    async fn handle_key_search_focused_routes_to_search_handler() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.search_focused = true;
        handle_key(
            &mut app,
            make_key(KeyCode::Esc),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(!app.search_focused);
    }

    #[tokio::test]
    async fn handle_key_qso_list_focused_routes_to_list_handler() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.qso_list_focused = true;
        app.qso_selected = Some(0);
        handle_key(
            &mut app,
            make_key(KeyCode::Esc),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(!app.qso_list_focused);
    }

    #[tokio::test]
    async fn handle_key_f2_from_qso_list_loads_selected_qso_into_advanced() {
        use crate::form::AdvancedTab;

        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.recent_qsos.push(make_qso("q1", "K7ABC"));

        handle_key(
            &mut app,
            make_key(KeyCode::F(3)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.qso_list_focused);

        handle_key(
            &mut app,
            make_key(KeyCode::F(2)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );

        assert!(matches!(app.view, View::Advanced));
        assert!(!app.qso_list_focused);
        assert_eq!(app.editing_local_id.as_deref(), Some("q1"));
        assert_eq!(app.form.callsign, "K7ABC");
        assert_eq!(app.form.advanced_tab, AdvancedTab::Core);
    }

    #[tokio::test]
    async fn handle_key_f8_toggles_rig_control() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        assert!(app.rig_control_enabled);
        handle_key(
            &mut app,
            make_key(KeyCode::F(8)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(!app.rig_control_enabled);
        assert!(app.rig_info.is_none());
        handle_key(
            &mut app,
            make_key(KeyCode::F(8)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.rig_control_enabled);
    }

    #[tokio::test]
    async fn handle_key_f8_works_from_help_view() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.view = View::Help;
        handle_key(
            &mut app,
            make_key(KeyCode::F(8)),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(!app.rig_control_enabled);
    }

    fn rig_snapshot(frequency_hz: u64, band: Option<&str>, mode: Option<&str>) -> app::RigInfo {
        app::RigInfo {
            frequency_display: String::new(),
            frequency_hz,
            band: band.map(str::to_string),
            mode: mode.map(str::to_string),
            submode: None,
            frequency_rx_hz: None,
            band_rx: None,
            tx_power_watts: None,
            status: app::RigStatus::Connected,
            error_message: None,
        }
    }

    #[test]
    fn rig_tracks_complete_operating_tuple_during_active_contact() {
        let mut app = make_app();
        let mut initial = rig_snapshot(14_225_000, Some("20M"), Some("SSB"));
        initial.submode = Some("USB".into());
        initial.frequency_rx_hz = Some(14_226_000);
        initial.band_rx = Some("20M".into());
        apply_rig_snapshot(&mut app, Some(initial));
        app.form.callsign = "N0CALL".into();
        app.qso_timer_active = true;
        app.form.rst_sent = "57".into();
        app.form.frequency_mhz = "14.229.000".into();

        let mut next = rig_snapshot(7_030_500, Some("40M"), Some("CW"));
        next.frequency_rx_hz = Some(7_032_000);
        next.band_rx = Some("40M".into());
        apply_rig_snapshot(&mut app, Some(next));

        assert_eq!(app.form.callsign, "N0CALL");
        assert_eq!(app.form.frequency_mhz, "7.030.500");
        assert_eq!(BANDS[app.form.band_idx], "40M");
        assert_eq!(MODES[app.form.mode_idx], "CW");
        assert_eq!(app.form.rst_sent, "57");
        assert_eq!(app.form.rst_rcvd, "599");
        assert!(app.form.submode_override.is_empty());
        assert_eq!(app.form.rig_frequency_rx_hz, Some(7_032_000));
        assert_eq!(app.form.rig_band_rx.as_deref(), Some("40M"));

        apply_rig_snapshot(
            &mut app,
            Some(rig_snapshot(7_031_000, Some("40M"), Some("CW"))),
        );
        assert_eq!(app.form.rig_frequency_rx_hz, None);
        assert_eq!(app.form.rig_band_rx, None);
    }

    #[test]
    fn rig_rejects_incomplete_or_unsupported_operating_tuples() {
        let mut app = make_app();
        app.form.callsign = "N0CALL".into();
        let mut baseline = rig_snapshot(14_225_000, Some("20M"), Some("SSB"));
        baseline.frequency_rx_hz = Some(14_226_000);
        baseline.band_rx = Some("20M".into());
        apply_rig_snapshot(&mut app, Some(baseline));

        let mut disconnected = rig_snapshot(7_100_000, Some("40M"), Some("CW"));
        disconnected.status = app::RigStatus::Disconnected;
        let mut error = rig_snapshot(7_100_000, Some("40M"), Some("CW"));
        error.status = app::RigStatus::Error;
        for mut invalid in [
            rig_snapshot(0, Some("40M"), Some("CW")),
            rig_snapshot(7_100_000, None, Some("CW")),
            rig_snapshot(7_100_000, Some("unknown"), Some("CW")),
            rig_snapshot(7_100_000, Some("40M"), None),
            rig_snapshot(7_100_000, Some("40M"), Some("unknown")),
            disconnected,
            error,
        ] {
            invalid.frequency_rx_hz = Some(7_200_000);
            invalid.band_rx = Some("40M".into());
            apply_rig_snapshot(&mut app, Some(invalid));
            assert_eq!(app.form.frequency_mhz, "14.225.000");
            assert_eq!(BANDS[app.form.band_idx], "20M");
            assert_eq!(MODES[app.form.mode_idx], "SSB");
            assert_eq!(app.form.rig_frequency_rx_hz, Some(14_226_000));
            assert_eq!(app.form.rig_band_rx.as_deref(), Some("20M"));
        }
        apply_rig_snapshot(&mut app, None);
        assert_eq!(app.form.frequency_mhz, "14.225.000");
        assert_eq!(BANDS[app.form.band_idx], "20M");
        assert_eq!(MODES[app.form.mode_idx], "SSB");
    }

    #[test]
    fn rig_uses_supported_submode_from_same_snapshot() {
        let mut app = make_app();
        app.form.callsign = "N0CALL".into();
        app.form.submode_override = "LSB".into();
        let mut rig = rig_snapshot(14_080_000, Some("20M"), Some("MFSK"));
        rig.submode = Some("FT4".into());
        apply_rig_snapshot(&mut app, Some(rig));
        assert_eq!(MODES[app.form.mode_idx], "FT4");
        assert_eq!(app.form.submode_override, "FT4");

        let mut rig = rig_snapshot(14_070_000, Some("20M"), Some("PSK"));
        rig.submode = Some("PSK31".into());
        apply_rig_snapshot(&mut app, Some(rig));
        assert_eq!(MODES[app.form.mode_idx], "PSK31");
        assert_eq!(app.form.submode_override, "PSK31");

        let mut rig = rig_snapshot(14_225_000, Some("20M"), Some("SSB"));
        rig.submode = Some("USB".into());
        apply_rig_snapshot(&mut app, Some(rig));
        assert_eq!(MODES[app.form.mode_idx], "SSB");
        assert_eq!(app.form.submode_override, "USB");

        let mut rig = rig_snapshot(7_030_000, Some("40M"), Some("CW"));
        rig.submode = Some("USB".into());
        apply_rig_snapshot(&mut app, Some(rig));
        assert_eq!(MODES[app.form.mode_idx], "CW");
        assert!(app.form.submode_override.is_empty());
    }

    #[test]
    fn rig_off_and_historical_edits_keep_manual_operating_fields() {
        for editing in [false, true] {
            let mut app = make_app();
            app.form.callsign = "N0CALL".into();
            app.form.frequency_mhz = "7.100.000".into();
            app.form.band_idx = BANDS.iter().position(|band| *band == "40M").unwrap();
            app.form.mode_idx = MODES.iter().position(|mode| *mode == "CW").unwrap();
            app.form.rig_frequency_rx_hz = Some(7_102_000);
            app.form.rig_band_rx = Some("40M".into());
            if editing {
                app.editing_local_id = Some("stored-qso".into());
            } else {
                app.rig_control_enabled = false;
            }
            apply_rig_snapshot(
                &mut app,
                Some(rig_snapshot(14_225_000, Some("20M"), Some("SSB"))),
            );
            assert_eq!(app.form.frequency_mhz, "7.100.000");
            assert_eq!(BANDS[app.form.band_idx], "40M");
            assert_eq!(MODES[app.form.mode_idx], "CW");
            assert_eq!(app.form.rig_frequency_rx_hz, Some(7_102_000));
            assert_eq!(app.form.rig_band_rx.as_deref(), Some("40M"));
        }
    }

    #[test]
    fn rig_power_autofill_preserves_manual_values() {
        let mut app = make_app();
        let mut rig = rig_snapshot(14_225_000, Some("20M"), Some("SSB"));
        rig.tx_power_watts = Some(50.125);
        apply_rig_snapshot(&mut app, Some(rig));
        assert_eq!(app.form.tx_power, "50.125");

        let mut rig = rig_snapshot(14_225_000, Some("20M"), Some("SSB"));
        rig.tx_power_watts = Some(80.0);
        apply_rig_snapshot(&mut app, Some(rig));
        assert_eq!(app.form.tx_power, "80");

        app.form.tx_power = "25".into();
        apply_rig_snapshot(
            &mut app,
            Some(rig_snapshot(14_225_000, Some("20M"), Some("SSB"))),
        );
        assert_eq!(app.form.tx_power, "25");
    }

    #[tokio::test]
    async fn rig_update_during_save_keeps_payload_and_resets_to_latest_operating_tuple() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup_tx, _lookup_rx) = make_watch();
        let (rig_tx, _rig_rx) = make_rig_watch();
        let mut app = make_app();
        app.form.callsign = "N0CALL".into();
        apply_rig_snapshot(
            &mut app,
            Some(rig_snapshot(14_225_000, Some("20M"), Some("SSB"))),
        );
        app.pending_save = Some((app.form.clone(), None, app.draft_generation));

        let mut next = rig_snapshot(7_030_000, Some("40M"), Some("CW"));
        next.frequency_rx_hz = Some(7_032_000);
        next.band_rx = Some("40M".into());
        apply_rig_snapshot(&mut app, Some(next));
        let saved = &app.pending_save.as_ref().unwrap().0;
        assert_eq!(saved.frequency_mhz, "14.225.000");
        assert_eq!(BANDS[saved.band_idx], "20M");
        assert_eq!(MODES[saved.mode_idx], "SSB");
        handle_event(
            &mut app,
            AppEvent::QsoLogged("q1".into()),
            &tx,
            &lookup_tx,
            &rig_tx,
            "",
        );
        assert!(app.form.callsign.is_empty());
        assert_eq!(app.form.frequency_mhz, "7.030.000");
        assert_eq!(BANDS[app.form.band_idx], "40M");
        assert_eq!(MODES[app.form.mode_idx], "CW");
        assert_eq!(app.form.rig_frequency_rx_hz, Some(7_032_000));
        assert_eq!(app.form.rig_band_rx.as_deref(), Some("40M"));
    }
    #[tokio::test]
    async fn active_list_rejects_purge_and_modified_delete_keys() {
        let (lookup, _rx) = make_watch();
        let mut app = make_app();
        app.recent_qsos.push(make_qso("1", "K7ABC"));
        app.qso_list_focused = true;
        app.qso_selected = Some(0);
        for key in [
            make_key(KeyCode::Char('p')),
            make_key(KeyCode::Char('P')),
            make_key_with_mod(KeyCode::Char('d'), KeyModifiers::CONTROL),
            make_key_with_mod(KeyCode::Delete, KeyModifiers::ALT),
        ] {
            handle_qso_list_key(&mut app, key, &lookup);
            assert!(matches!(app.view, View::LogEntry));
            assert!(app.delete_candidate_id.is_none());
        }
    }

    #[tokio::test]
    async fn modal_commands_preserve_list_focus_and_delete_target() {
        let (tx, mut rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup, _lookup_rx) = make_watch();
        let (rig, _rig_rx) = make_rig_watch();
        let press = |app: &mut App, key| handle_key(app, key, &tx, &lookup, &rig, "");
        let mut app = make_app();
        app.recent_qsos = vec![make_qso("1", "K7ABC"), make_qso("2", "W1AW")];
        app.qso_list_focused = true;
        app.qso_selected = Some(1);
        press(&mut app, make_key(KeyCode::F(1)));
        press(&mut app, make_key(KeyCode::Esc));
        assert!(app.qso_list_focused);
        assert_eq!(app.qso_selected, Some(1));
        press(&mut app, make_key(KeyCode::Char('d')));
        for code in [KeyCode::F(8), KeyCode::F(9), KeyCode::F(11), KeyCode::F(12)] {
            press(&mut app, make_key(code));
        }
        press(
            &mut app,
            make_key_with_mod(KeyCode::Enter, KeyModifiers::ALT),
        );
        assert!(app.reconciliation.is_none());
        assert_eq!(app.delete_candidate_id.as_deref(), Some("2"));
        assert!(rx.try_recv().is_err());
        press(&mut app, make_key(KeyCode::Esc));
        assert!(matches!(app.view, View::LogEntry));
        press(&mut app, make_key(KeyCode::F(4)));
        assert!(app.search_focused);
        press(&mut app, make_key(KeyCode::F(1)));
        assert!(matches!(app.view, View::Help));
        press(&mut app, make_key(KeyCode::Esc));
        assert!(app.search_focused);
    }

    #[tokio::test]
    async fn control_encodings_select_or_clear_only_the_visible_field() {
        let (tx, _rx) = mpsc::unbounded_channel::<AppEvent>();
        let (lookup, _lookup_rx) = make_watch();
        let (rig, _rig_rx) = make_rig_watch();
        let ctrl = |app: &mut App, code| {
            handle_key(
                app,
                make_key_with_mod(code, KeyModifiers::CONTROL),
                &tx,
                &lookup,
                &rig,
                "",
            );
        };
        for code in [
            KeyCode::Char('h'),
            KeyCode::Backspace,
            KeyCode::Delete,
            KeyCode::Char('u'),
        ] {
            let mut app = make_app();
            app.form.callsign = "W1AW".into();
            app.form.focused = Field::Comment;
            app.form.comment = "original".into();
            ctrl(&mut app, KeyCode::Char('a'));
            assert_eq!(app.form.comment, "original");
            assert!(app.form.field_selected);
            app.form.field_selected = false;
            ctrl(&mut app, code);
            assert!(app.form.comment.is_empty());
            assert_eq!(app.form.callsign, "W1AW");
        }
    }
}
