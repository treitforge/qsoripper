use super::{
    handle,
    panel::{Focus, Panel},
    rpc::Reply,
    Message, Portable, Remote,
};
use crate::{
    app::{App, CallsignInfo},
    apply_lookup_result,
    events::AppEvent,
    form::Field,
    grpc,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use qsoripper_core::proto::qsoripper::{
    domain::{
        ActivationSession, ActivationStatus, ActivityCatalogStatus, ActivityLocation,
        ActivityProgram, QsoRecord,
    },
    services::GetActiveActivationResponse,
};
use tokio::sync::mpsc::{self, UnboundedSender};
use tonic::transport::Channel;

struct Station {
    events: UnboundedSender<AppEvent>,
    channel: Channel,
}

impl Station {
    fn new() -> Self {
        Self {
            events: mpsc::unbounded_channel().0,
            channel: grpc::create_channel("http://127.0.0.1:0").unwrap(),
        }
    }

    fn remote(&self) -> Remote<'_> {
        Remote {
            events: &self.events,
            channel: &self.channel,
        }
    }

    fn press(&self, app: &mut App, code: KeyCode) {
        handle(app, KeyEvent::new(code, KeyModifiers::NONE), self.remote());
    }

    fn reply(&self, app: &mut App, id: u64, reply: Reply) {
        Portable::receive(app, Message { id, reply }, self.remote());
    }
}

fn panel(app: &mut App) -> &mut Panel {
    app.portable.panel.as_mut().unwrap()
}

fn visit() -> ActivationSession {
    ActivationSession {
        session_id: "visit-1".into(),
        status: ActivationStatus::Active.into(),
        program: ActivityProgram::Pota.into(),
        references: vec!["US-0001".into(), "US-0002".into(), "US-0003".into()],
        ..ActivationSession::default()
    }
}

#[tokio::test]
async fn late_status_and_site_results_cannot_overwrite_current_input() {
    let station = Station::new();
    let mut app = App::new(String::new());
    app.portable.check(station.remote(), true);
    let old = app.portable.check;
    app.portable.check(station.remote(), true);
    let current = app.portable.check;
    station.reply(
        &mut app,
        current,
        Reply::Active(Ok(GetActiveActivationResponse {
            session: Some(visit()),
            qso_count: Some(44),
        })),
    );
    station.reply(&mut app, old, Reply::Active(Err("old error")));
    assert!(app.portable.label().contains("US-0001 +2"));
    assert!(app.portable.label().contains("44 QSOs"));

    app.form.worked_sites = "US-0001".into();
    Portable::after_event(&mut app, station.remote());
    let old = app.portable.hint.id;
    app.form.worked_sites = "US-".into();
    Portable::after_event(&mut app, station.remote());
    station.reply(
        &mut app,
        old,
        Reply::Hint(Ok(Some(ActivityLocation::default()))),
    );
    assert!(app.portable.site_hint(&app).contains("Separate sites"));
    app.form.worked_sites = "W7O/CC-001".into();
    Portable::after_event(&mut app, station.remote());
    let id = app.portable.hint.id;
    station.reply(&mut app, id, Reply::Hint(Err("offline")));
    assert!(app
        .portable
        .site_hint(&app)
        .contains("Exact references still work"));
    app.form.callsign = "K7ABC".into();
    assert!(grpc::build_new_qso(&app.form, None).is_ok());
}

#[tokio::test]
async fn uncertain_starts_reuse_the_uuid_only_for_an_unchanged_request() {
    let station = Station::new();
    let mut app = App::new(String::new());
    app.portable.panel = Some(Panel::default());
    panel(&mut app).refs = "US-0001".into();
    station.press(&mut app, KeyCode::F(6));
    let first = app.portable.retry.clone().unwrap();
    let action = panel(&mut app).action;
    station.reply(&mut app, action, Reply::Changed(Err("unknown")));
    station.press(&mut app, KeyCode::F(6));
    assert_eq!(app.portable.retry.as_ref(), Some(&first));
    let next = panel(&mut app).action;
    station.reply(&mut app, action, Reply::Changed(Ok(visit())));
    assert_eq!(panel(&mut app).action, next);
    station.reply(&mut app, next, Reply::Changed(Err("unknown")));
    panel(&mut app).refs = "US-0002".into();
    station.press(&mut app, KeyCode::F(6));
    assert_ne!(
        app.portable.retry.as_ref().unwrap().operation_id,
        first.operation_id
    );
}

#[test]
fn lookup_never_fills_a_portable_home_grid_or_clears_an_operator_grid() {
    let mut app = App::new(String::new());
    app.form.callsign = "W1AW".into();
    let info = || {
        Some(CallsignInfo {
            callsign: "W1AW".into(),
            grid: Some("FN31".into()),
            name: None,
            qth: None,
            country: None,
            cq_zone: None,
            dxcc: None,
        })
    };
    apply_lookup_result(&mut app, info());
    assert_eq!(app.form.worked_grid, "FN31");
    app.form.worked_sites = "US-0012".into();
    super::protect_worked_grid(&mut app);
    assert!(app.form.worked_grid.is_empty());
    apply_lookup_result(&mut app, info());
    assert!(app.form.worked_grid.is_empty());
    app.form.worked_grid = "CN87".into();
    super::protect_worked_grid(&mut app);
    assert_eq!(app.form.worked_grid, "CN87");
    assert!(!app.lookup_owned_fields.contains(&Field::WorkedGrid));
}

#[test]
fn failed_catalog_updates_stay_visible_with_or_without_cached_sites() {
    let mut status = ActivityCatalogStatus {
        last_error: Some("Source unavailable.".into()),
        ..Default::default()
    };
    let empty = super::panel::catalog_text(&status);
    assert!(empty.contains("failed"));
    assert!(empty.contains("offline"));
    status.location_count = 45;
    status.stale = true;
    let cached = super::panel::catalog_text(&status);
    assert!(cached.contains("45 sites"));
    assert!(cached.contains("Stale"));
    assert!(cached.contains("failed"));
    status.refreshing = true;
    assert!(super::panel::catalog_text(&status).contains("Updating"));
}

#[tokio::test]
async fn catalog_shortcuts_preserve_two_drafts_and_reject_an_old_selection() {
    let station = Station::new();
    let mut app = App::new(String::new());
    station.press(&mut app, KeyCode::Char('p'));
    panel(&mut app).refs = "US-0001".into();
    station.press(&mut app, KeyCode::F(2));
    panel(&mut app).refs = "W7O/CC-001".into();
    station.press(&mut app, KeyCode::F(2));
    assert_eq!(panel(&mut app).refs, "US-0001");
    station.press(&mut app, KeyCode::Tab);
    station.press(&mut app, KeyCode::Tab);
    assert_eq!(panel(&mut app).focus, Focus::Query);
    station.press(&mut app, KeyCode::Char('a'));
    station.press(&mut app, KeyCode::Enter);
    let id = panel(&mut app).searching;
    station.press(&mut app, KeyCode::Char('b'));
    station.reply(
        &mut app,
        id,
        Reply::Search(Ok(vec![ActivityLocation::default()])),
    );
    assert!(panel(&mut app).sites.is_empty());
    station.press(&mut app, KeyCode::Home);
    station.press(&mut app, KeyCode::Delete);
    station.press(&mut app, KeyCode::Char('é'));
    station.press(&mut app, KeyCode::End);
    station.press(&mut app, KeyCode::Backspace);
    assert_eq!(panel(&mut app).query, "é");
    station.press(&mut app, KeyCode::Esc);
    assert!(!app.portable.is_open());
}

#[tokio::test]
async fn selective_reassignment_keeps_local_drafts_and_rejects_conflicting_edits() {
    let station = Station::new();
    let mut app = App::new(String::new());
    let source = QsoRecord {
        local_id: "contact".into(),
        worked_callsign: "K7TST".into(),
        my_pota_refs: vec!["US-0010".into()],
        comment: Some("base".into()),
        ..QsoRecord::default()
    };
    app.editing_source_record = Some(source.clone());
    app.editing_local_id = Some(source.local_id.clone());
    app.form.callsign = "K7TST".into();
    app.form.local_sites = "US-0010".into();
    app.editing_initial_form = Some(app.form.clone());
    app.form.local_sites = "US-0011".into();
    app.form.comment = "unsaved".into();
    app.portable.panel = Some(Panel::default());
    panel(&mut app).sessions.push(visit());
    station.press(&mut app, KeyCode::F(9));
    assert!(panel(&mut app).confirm.is_none());
    assert!(panel(&mut app).message.contains("Save local"));
    app.form.local_sites = "US-0010".into();
    station.press(&mut app, KeyCode::F(9));
    assert!(
        panel(&mut app)
            .confirm
            .as_ref()
            .unwrap()
            .replace_local_references
    );
    station.press(&mut app, KeyCode::Char('n'));
    assert!(panel(&mut app).confirm.is_none());
    let updated = QsoRecord {
        my_pota_refs: visit().references,
        activation_session_id: Some("visit-1".into()),
        comment: Some("theirs".into()),
        ..source
    };
    super::apply_link(&mut app, &updated);
    assert_eq!(app.form.comment, "unsaved");
    assert_eq!(app.form.local_sites, "US-0001,US-0002,US-0003");
    assert_eq!(
        app.editing_initial_form.as_ref().unwrap().local_sites,
        app.form.local_sites
    );
    assert_eq!(
        app.editing_source_record
            .as_ref()
            .unwrap()
            .comment
            .as_deref(),
        Some("base")
    );
}

#[tokio::test]
async fn export_path_input_does_not_change_the_selected_visit() {
    let station = Station::new();
    let mut app = App::new(String::new());
    app.portable.panel = Some(Panel::default());
    panel(&mut app)
        .sessions
        .extend([visit(), ActivationSession::default()]);
    handle(
        &mut app,
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
        station.remote(),
    );
    station.press(&mut app, KeyCode::Down);
    station.press(&mut app, KeyCode::F(7));
    assert_eq!(panel(&mut app).index, 0);
    assert_eq!(panel(&mut app).action, 0);
    assert_eq!(panel(&mut app).focus, Focus::Export);
    station.press(&mut app, KeyCode::Esc);
    assert_eq!(panel(&mut app).focus, Focus::Visits);
}
