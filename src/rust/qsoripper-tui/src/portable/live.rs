//! Exercise normal key dispatch, background requests, drawing and the journal against a test engine.
//! Only `tests/Run-EngineConformance.ps1 -IncludeTui` supplies these isolated paths.

use std::{env, fs, path::PathBuf, time::Duration};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use qsoripper_core::proto::qsoripper::{
    domain::QsoRecord,
    services::{
        developer_control_service_client::DeveloperControlServiceClient,
        setup_service_client::SetupServiceClient, GetRuntimeConfigRequest, GetSetupStatusRequest,
    },
};
use ratatui::{backend::TestBackend, Terminal};
use tokio::sync::{mpsc, watch};
use tonic::transport::Channel;

use super::{panel::Focus, Portable, Remote};
use crate::{
    app::App,
    events::{AppEvent, LookupSender},
    grpc, handle_event_with_channel, ui,
};

struct Operator {
    app: App,
    channel: Channel,
    tx: mpsc::UnboundedSender<AppEvent>,
    rx: mpsc::UnboundedReceiver<AppEvent>,
    lookup: LookupSender,
    _lookup_rx: crate::events::LookupReceiver,
    rig: watch::Sender<bool>,
    root: PathBuf,
}

impl Operator {
    async fn isolated() -> Self {
        let endpoint = env::var("QSORIPPER_TUI_TEST_ENDPOINT").unwrap();
        let addr: std::net::SocketAddr = endpoint.strip_prefix("http://").unwrap().parse().unwrap();
        assert!(addr.ip().is_loopback());
        let run = fs::canonicalize(env::var_os("QSORIPPER_TUI_TEST_ROOT").unwrap()).unwrap();
        assert!(run.join(".merge-conformance-fixture").is_file());
        let config = fs::canonicalize(env::var_os("QSORIPPER_TUI_TEST_CONFIG").unwrap()).unwrap();
        assert!(config.starts_with(&run));
        let channel = grpc::create_channel(&endpoint).unwrap();
        let setup = SetupServiceClient::new(channel.clone())
            .get_setup_status(GetSetupStatusRequest {})
            .await
            .unwrap()
            .into_inner()
            .status
            .unwrap();
        assert_eq!(fs::canonicalize(setup.config_path).unwrap(), config);
        assert_eq!(setup.station_profile.unwrap().station_callsign, "K7TST");
        let runtime = DeveloperControlServiceClient::new(channel.clone())
            .get_runtime_config(GetRuntimeConfigRequest {})
            .await
            .unwrap()
            .into_inner()
            .snapshot
            .unwrap();
        let storage = env::var("QSORIPPER_TUI_TEST_STORAGE").unwrap();
        assert_eq!(runtime.active_storage_backend.to_ascii_lowercase(), storage);
        if storage == "sqlite" {
            assert!(fs::canonicalize(runtime.persistence_location.unwrap())
                .unwrap()
                .starts_with(&run));
        } else {
            assert_eq!(storage, "memory");
        }
        let root = run.join(format!("tui-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let mut app = App::new(endpoint);
        app.engine_status = crate::events::probe_engine_health(channel.clone()).await;
        app.operation_dir = Some(root.join("pending"));
        app.rejected_dir = Some(root.join("rejected"));
        let (tx, rx) = mpsc::unbounded_channel();
        let (lookup, lookup_rx) = watch::channel(None);
        Self {
            app,
            channel,
            tx,
            rx,
            lookup,
            _lookup_rx: lookup_rx,
            rig: watch::channel(false).0,
            root,
        }
    }

    fn dispatch(&mut self, event: AppEvent) {
        handle_event_with_channel(
            &mut self.app,
            event,
            &self.channel,
            &self.tx,
            &self.lookup,
            &self.rig,
        );
        Portable::after_event(
            &mut self.app,
            Remote {
                channel: &self.channel,
                events: &self.tx,
            },
        );
    }

    fn press(&mut self, code: KeyCode) {
        self.dispatch(AppEvent::Key(KeyEvent::new(code, KeyModifiers::NONE)));
    }

    fn ctrl(&mut self, ch: char) {
        self.dispatch(AppEvent::Key(KeyEvent::new(
            KeyCode::Char(ch),
            KeyModifiers::CONTROL,
        )));
    }

    fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            self.press(KeyCode::Char(ch));
        }
    }

    async fn wait(&mut self, ready: impl Fn(&App) -> bool) {
        let result = tokio::time::timeout(Duration::from_secs(10), async {
            while !ready(&self.app) {
                let event = self.rx.recv().await.unwrap();
                self.dispatch(event);
            }
        })
        .await;
        assert!(
            result.is_ok(),
            "TUI timed out. Visit: {:?}. Logger: {:?}.",
            self.app.portable.panel.as_ref().map(|p| &p.message),
            self.app.status_message.as_ref().map(|s| &s.text)
        );
    }

    fn capture(&self, name: &str, expected: &[&str]) {
        for (width, height) in [(80, 24), (120, 36)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|f| ui::render_ui(&self.app, f)).unwrap();
            let text = terminal
                .backend()
                .buffer()
                .content
                .chunks(usize::from(width))
                .map(|line| {
                    line.iter()
                        .map(ratatui::buffer::Cell::symbol)
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n");
            fs::write(
                self.root.join(format!("{name}-{width}x{height}.txt")),
                &text,
            )
            .unwrap();
            for s in expected {
                assert!(text.contains(s), "Missing {s}\n{text}");
            }
        }
    }

    fn contact(&self) -> &QsoRecord {
        let rows = self
            .app
            .recent_qsos
            .iter()
            .filter(|r| r.callsign == "W1TUI")
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 1);
        &rows.first().unwrap().source_record
    }
}

#[tokio::test]
#[ignore = "Requires the isolated dual-engine fixture in Run-EngineConformance.ps1 -IncludeTui"]
async fn portable_visit() {
    use KeyCode::{Enter, Esc, F};
    let mut op = Box::pin(Operator::isolated()).await;
    op.ctrl('p');
    op.ctrl('f');
    op.type_text("Acadia");
    op.press(Enter);
    op.wait(|a| {
        a.portable
            .panel
            .as_ref()
            .is_some_and(|p| p.focus == Focus::Matches)
    })
    .await;
    op.capture("catalog", &["Local matches", "US-0001", "Acadia", "Ctrl+G"]);
    op.press(Enter);
    op.press(KeyCode::End);
    op.type_text(",us-0002");
    op.press(F(6));
    op.wait(|a| {
        a.portable.state.session.is_some()
            && a.portable.panel.as_ref().is_some_and(|p| {
                p.session().is_some_and(|s| {
                    s.status() == qsoripper_core::proto::qsoripper::domain::ActivationStatus::Active
                })
            })
    })
    .await;
    op.capture(
        "visits",
        &["Active POTA US-0001,US-0002", "Acadia", "F7 Stop"],
    );
    let id = op
        .app
        .portable
        .state
        .session
        .as_ref()
        .unwrap()
        .session_id
        .clone();
    op.press(F(6));
    op.capture("conflict", &["Stop the active visit"]);
    op.press(Esc);
    op.type_text("w1tui");
    op.ctrl('g');
    op.type_text("w7o/cc-001");
    op.wait(|a| a.portable.hint.site.is_some()).await;
    op.capture(
        "logging",
        &["W1TUI", "W7O/CC-001", "Marys Peak", " km", " deg", "0 QSOs"],
    );
    op.type_text(",us-0015,us-10000");
    op.press(F(10));
    op.wait(|a| {
        a.recent_qsos.iter().any(|r| r.callsign == "W1TUI") && a.portable.state.qso_count == Some(1)
    })
    .await;
    assert!(op.app.form.worked_sites.is_empty());
    assert_eq!(op.contact().activation_session_id.as_ref(), Some(&id));
    assert_eq!(op.contact().my_pota_refs, ["US-0001", "US-0002"]);
    assert_eq!(op.contact().pota_refs, ["US-0015", "US-10000"]);
    assert_eq!(op.contact().sota_ref.as_deref(), Some("W7O/CC-001"));
    assert!(op.contact().worked_grid.is_none());
    op.ctrl('p');
    op.wait(|a| {
        a.portable
            .panel
            .as_ref()
            .is_some_and(|p| p.count == Some(1))
    })
    .await;
    op.press(F(7));
    op.wait(stopped).await;
    op.press(F(8));
    op.wait(|a| a.portable.state.session.is_some()).await;
    assert_eq!(
        op.app.portable.state.session.as_ref().unwrap().session_id,
        id
    );
    op.press(F(7));
    op.wait(stopped).await;
    op.export().await;
    op.press(Esc);
    correct_visit(&mut op, &id).await;
    prepare_dual_program_contact(&mut op).await;
}

async fn prepare_dual_program_contact(op: &mut Operator) {
    use KeyCode::{Down, Enter, Esc, F};
    op.press(Esc);
    op.ctrl('p');
    op.type_text("us-0001,w7o/cc-001");
    op.press(F(6));
    op.wait(|a| {
        a.portable.state.session.is_some()
            && a.portable.panel.as_ref().is_some_and(|p| p.action == 0)
    })
    .await;
    let visit = op
        .app
        .portable
        .state
        .session
        .as_ref()
        .unwrap()
        .session_id
        .clone();
    op.press(Esc);
    op.ctrl('o');
    op.wait(|a| {
        a.portable
            .spots
            .as_ref()
            .is_some_and(|p| p.selected().is_some())
    })
    .await;
    for _ in 0..5 {
        if op
            .app
            .portable
            .spots
            .as_ref()
            .and_then(super::spots::Spots::selected)
            .is_some_and(|s| s.references == ["US-0015", "US-10000"])
        {
            break;
        }
        op.press(Down);
    }
    op.wait(|a| {
        a.portable
            .spots
            .as_ref()
            .is_some_and(|p| p.companion().is_some())
    })
    .await;
    op.press(KeyCode::Char(' '));
    op.capture(
        "live-spots",
        &[
            "POTA connected",
            "SOTA connected",
            "K7HNT/P",
            "14.062.500",
            "CW?",
            "Check inferred mode",
            "0 km",
            "[x] Space also include SOTA",
            "W7O/CC-002",
            "Enter prepare QSO",
        ],
    );
    op.press(Enter);
    assert!(!op.app.portable.is_open());
    assert_eq!(op.app.form.callsign, "K7HNT/P");
    assert_eq!(op.app.form.frequency_mhz, "14.062.500");
    assert_eq!(op.app.form.worked_sites, "US-0015,US-10000,W7O/CC-002");
    assert_eq!(op.app.portable.state.qso_count, Some(0));
    assert!(op.app.pending_create.is_none() && op.app.pending_save.is_none());
    op.press(F(10));
    op.wait(|a| {
        a.portable.state.qso_count == Some(1)
            && a.recent_qsos
                .iter()
                .any(|r| r.source_record.activation_session_id.as_ref() == Some(&visit))
    })
    .await;
    let saved = &op
        .app
        .recent_qsos
        .iter()
        .find(|r| r.source_record.activation_session_id.as_ref() == Some(&visit))
        .unwrap()
        .source_record;
    assert_eq!(saved.my_pota_refs, ["US-0001"]);
    assert_eq!(saved.my_sota_ref.as_deref(), Some("W7O/CC-001"));
    assert_eq!(saved.pota_refs, ["US-0015", "US-10000"]);
    assert_eq!(saved.sota_ref.as_deref(), Some("W7O/CC-002"));
    assert!(op.app.form.spot_review.is_none());
    assert_eq!(op.app.form.focused, crate::form::Field::Callsign);
    op.ctrl('p');
    op.press(F(7));
    op.wait(stopped).await;
    op.press(Esc);
}

async fn correct_visit(op: &mut Operator, id: &str) {
    use KeyCode::{Enter, Esc, F};
    let original = op.contact().station_snapshot.clone();
    op.press(F(4));
    op.type_text("W1TUI");
    op.press(Enter);
    op.press(F(2));
    assert_eq!(op.app.form.local_sites, "US-0001,US-0002");
    op.capture(
        "editing",
        &["Local sites", "US-0001,US-0002", "Worked Ctrl+G"],
    );
    op.ctrl('p');
    op.wait(|a| {
        a.portable
            .panel
            .as_ref()
            .is_some_and(|p| p.count == Some(1))
    })
    .await;
    op.press(F(10));
    op.capture("detach", &["Detach contact?", "Y / N"]);
    op.press(Esc);
    assert_eq!(
        op.app
            .editing_source_record
            .as_ref()
            .unwrap()
            .activation_session_id
            .as_deref(),
        Some(id)
    );
    op.press(F(10));
    op.type_text("y");
    op.wait(|a| {
        a.editing_source_record
            .as_ref()
            .is_some_and(|q| q.activation_session_id.is_none())
    })
    .await;
    op.press(F(2));
    op.type_text("w7o/cc-001");
    op.press(F(6));
    op.wait(|a| {
        a.portable.state.session.is_some()
            && a.portable
                .panel
                .as_ref()
                .is_some_and(|p| p.session().is_some_and(|v| v.references == ["W7O/CC-001"]))
    })
    .await;
    op.press(F(9));
    op.type_text("y");
    op.wait(|a| a.form.local_sites == "US-0001,US-0002,W7O/CC-001")
        .await;
    op.press(F(7));
    op.wait(stopped).await;
    op.press(Esc);
    op.ctrl('g');
    op.type_text("us-0020");
    op.press(F(10));
    op.wait(|a| {
        a.recent_qsos
            .iter()
            .any(|r| r.callsign == "W1TUI" && r.source_record.pota_refs == ["US-0020"])
    })
    .await;
    assert_eq!(op.contact().station_snapshot, original);
    assert_eq!(op.contact().my_sota_ref.as_deref(), Some("W7O/CC-001"));
    assert!(op.contact().sota_ref.is_none());
}

fn stopped(app: &App) -> bool {
    app.portable.state.session.is_none()
        && app
            .portable
            .panel
            .as_ref()
            .is_some_and(|p| p.action == 0 && p.session().is_some_and(|s| s.ended_at.is_some()))
}

impl Operator {
    async fn export(&mut self) {
        let path = self.root.join("visit.adi");
        let filename = path.display().to_string();
        self.ctrl('e');
        self.type_text(&filename);
        self.press(KeyCode::Enter);
        self.wait(|a| a.portable.panel.as_ref().is_some_and(|p| p.action == 0))
            .await;
        let adif = fs::read_to_string(&path).unwrap();
        let upper = adif.to_ascii_uppercase();
        assert_eq!(upper.matches("<EOR>").count(), 1);
        assert!(upper.contains("<MY_POTA_REF:15>US-0001,US-0002"));
        assert!(upper.contains("<POTA_REF:16>US-0015,US-10000"));
        assert!(upper.contains("<SOTA_REF:10>W7O/CC-001"));
        self.ctrl('e');
        self.type_text(&filename);
        self.press(KeyCode::Enter);
        self.wait(|a| a.portable.panel.as_ref().is_some_and(|p| p.action == 0))
            .await;
        assert!(self
            .app
            .portable
            .panel
            .as_ref()
            .unwrap()
            .message
            .contains("already exists"));
        assert_eq!(fs::read_to_string(&path).unwrap(), adif);
        self.press(KeyCode::Esc);
    }
}
