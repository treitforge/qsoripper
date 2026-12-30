use super::*;
use crate::{
    app::{RigInfo, RigStatus},
    events::AppEvent,
    grpc,
};
use qsoripper_core::proto::qsoripper::services::TuneSpotResponse;
use tokio::sync::mpsc;
use tonic::transport::Channel;

struct TestEngine {
    events: mpsc::UnboundedSender<AppEvent>,
    channel: Channel,
}

impl TestEngine {
    fn new() -> Self {
        Self {
            events: mpsc::unbounded_channel().0,
            channel: grpc::create_channel("http://127.0.0.1:0").unwrap(),
        }
    }

    fn remote(&self) -> Remote<'_> {
        Remote {
            channel: &self.channel,
            events: &self.events,
        }
    }

    fn press(&self, panel: &mut Spots, app: &mut App, code: KeyCode) -> bool {
        panel.handle(app, KeyEvent::new(code, KeyModifiers::NONE), self.remote())
    }
}

fn report(source: SpotSource) -> Spot {
    Spot {
        source: source.into(),
        callsign: "K7HNT/P".into(),
        references: if source == SpotSource::Pota {
            vec!["US-0015".into(), "US-10000".into()]
        } else {
            vec!["W7O/CC-002".into()]
        },
        frequency_hz: 14_062_500,
        band: Band::Band20m.into(),
        mode: "CW".into(),
        ..Spot::default()
    }
}

fn reports() -> SpotSnapshot {
    SpotSnapshot {
        spots: vec![report(SpotSource::Pota), report(SpotSource::Sota)],
        ..SpotSnapshot::default()
    }
}

fn context() -> GetSpotContextResponse {
    GetSpotContextResponse {
        current: true,
        tuning_enabled: true,
        companion: Some(report(SpotSource::Pota)),
        worked_before: true,
        worked_this_visit: true,
        possible_duplicate: true,
        ..Default::default()
    }
}

#[test]
fn compact_and_wide_panels_keep_identity_warnings_and_actions_visible() {
    use qsoripper_core::proto::qsoripper::domain::{SpotFeedHealth, SpotFeedStatus};
    use ratatui::{backend::TestBackend, Terminal};
    let mut snapshot = reports();
    snapshot.feeds = [
        (SpotSource::Pota, SpotFeedStatus::Error),
        (SpotSource::Sota, SpotFeedStatus::Connected),
    ]
    .map(|(source, status)| SpotFeedHealth {
        source: source.into(),
        status: status.into(),
        ..Default::default()
    })
    .into();
    let park = snapshot.spots.first_mut().unwrap();
    park.mode.clear();
    park.stale = true;
    let summit = snapshot.spots.last_mut().unwrap();
    summit.distance_km = Some(321.0);
    summit.bearing_deg = Some(65.0);
    summit.mode_inferred = true;
    let panel = Spots {
        snapshot,
        index: Some(1),
        context: Some(context()),
        include: true,
        ..Default::default()
    };
    for (width, height) in [(80, 24), (120, 36)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| panel.render(frame, frame.area()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let text = buffer
            .content
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect::<String>();
        for label in [
            "POTA error",
            "SOTA connected",
            "Stale",
            "Unknown",
            "CW?",
            "14.062.500",
            "[x] Space also include POTA",
            "Possible duplicate this visit.",
            "321 km",
            "065 deg",
            "Tune frequency only.",
            "F6 tune radio",
            "Enter prepare QSO",
        ] {
            assert!(text.contains(label), "Missing {label} at {width}");
        }
    }
}

#[tokio::test]
async fn late_history_and_tune_replies_cannot_change_a_different_selection() {
    let engine = TestEngine::new();
    let mut app = App::new(String::new());
    let mut panel = Spots::open(engine.remote());
    panel.receive(
        panel.loading.unwrap(),
        Reply::Spots(Ok(reports())),
        engine.remote(),
    );
    let first = panel.checking.as_ref().unwrap().0;
    assert!(!engine.press(&mut panel, &mut app, KeyCode::Enter));
    engine.press(&mut panel, &mut app, KeyCode::Down);
    panel.receive(first, Reply::Context(Ok(context())), engine.remote());
    assert!(panel.context.is_none());
    assert!(!panel.can_tune());
    let second = panel.checking.as_ref().unwrap().0;
    panel.receive(second, Reply::Context(Ok(context())), engine.remote());
    assert!(panel.can_tune());
    assert!(!panel.include);
    assert!(panel.tuning.is_none());
    engine.press(&mut panel, &mut app, KeyCode::Char(' '));
    engine.press(&mut panel, &mut app, KeyCode::F(6));
    let tune = panel.tuning.unwrap();
    engine.press(&mut panel, &mut app, KeyCode::F(6));
    engine.press(&mut panel, &mut app, KeyCode::Up);
    assert_eq!(panel.tuning, Some(tune));
    assert_eq!(panel.index, Some(1));
    assert!(app.form.callsign.is_empty());
    panel.receive(tune, Reply::Tuned(Err("private detail")), engine.remote());
    assert!(panel.notice.contains("Tune failed"));
    panel.receive(
        tune,
        Reply::Tuned(Ok(TuneSpotResponse::default())),
        engine.remote(),
    );
    assert!(panel.notice.contains("Tune failed"));
    assert!(engine.press(&mut panel, &mut app, KeyCode::Enter));
    assert_eq!(app.form.worked_sites, "US-0015,US-10000,W7O/CC-002");
    assert_eq!(app.form.callsign, "K7HNT/P");
    assert_eq!(app.form.frequency_mhz, "14.062.500");
    assert_eq!(app.form.mode_str(), "CW");
    assert_eq!(app.form.rst_sent, "599");
    assert!(app
        .form
        .review_text()
        .unwrap()
        .contains("Possible duplicate this visit"));
    assert!(app.pending_save.is_none() && app.pending_create.is_none());
    assert!(app
        .status_message
        .as_ref()
        .unwrap()
        .text
        .contains("Tune failed"));
    app.form.frequency_mhz = "14.065.123".into();
    app.form.mode_idx = 2;
    app.rig_control_enabled = true;
    crate::apply_rig_snapshot(
        &mut app,
        Some(RigInfo {
            status: RigStatus::Connected,
            frequency_hz: 7_155_000,
            frequency_display: String::new(),
            frequency_rx_hz: None,
            band_rx: None,
            band: Some("40M".into()),
            mode: Some("SSB".into()),
            submode: None,
            tx_power_watts: None,
            error_message: None,
        }),
    );
    assert!(panel.prepare(&mut app).is_err());
    assert_eq!(app.form.frequency_mhz, "14.065.123");
    assert_eq!(app.form.mode_str(), "FT8");
}

#[tokio::test]
async fn reports_are_reviewed_and_never_replace_an_existing_contact() {
    let engine = TestEngine::new();
    let mut panel = Spots {
        snapshot: reports(),
        index: Some(0),
        context: Some(context()),
        ..Default::default()
    };
    panel.snapshot.spots.first_mut().unwrap().mode.clear();
    panel.snapshot.spots.first_mut().unwrap().age_seconds = 901;
    let mut app = App::new(String::new());
    app.form.mode_idx = 3;
    engine.press(&mut panel, &mut app, KeyCode::F(6));
    assert!(panel.tuning.is_none());
    app.editing_local_id = Some("saved".into());
    assert!(panel.prepare(&mut app).is_err());
    app.editing_local_id = None;
    app.form.local_sites = "US-0001,W7O/CC-001".into();
    panel.prepare(&mut app).unwrap();
    assert_eq!(app.form.local_sites, "US-0001,W7O/CC-001");
    assert_eq!(app.form.worked_sites, "US-0015,US-10000");
    assert_eq!(app.form.mode_str(), "FT4");
    assert!(app
        .form
        .review_text()
        .unwrap()
        .contains("Stale spot. Check mode"));
    panel.select(Some(1), engine.remote());
    let id = panel.checking.as_ref().unwrap().0;
    panel.receive(id, Reply::Context(Err("offline")), engine.remote());
    assert!(!panel.can_tune());
    let mut fresh = App::new(String::new());
    panel.prepare(&mut fresh).unwrap();
    assert_eq!(fresh.form.worked_sites, "W7O/CC-002");
    assert_eq!(fresh.form.review_text(), Some("History unavailable."));
}

#[tokio::test]
async fn refresh_does_not_switch_to_a_replacement_spot_or_carry_consent() {
    let engine = TestEngine::new();
    let mut app = App::new(String::new());
    let mut panel = Spots {
        snapshot: reports(),
        index: Some(1),
        context: Some(context()),
        include: true,
        ..Default::default()
    };
    engine.press(&mut panel, &mut app, KeyCode::F(6));
    panel.receive(
        panel.tuning.unwrap(),
        Reply::Tuned(Ok(TuneSpotResponse {
            frequency_hz: 14_062_500,
            radio_mode: String::new(),
        })),
        engine.remote(),
    );
    assert!(panel.notice.contains("Frequency only"));
    assert!(app.form.callsign.is_empty());
    engine.press(&mut panel, &mut app, KeyCode::F(5));
    let mut update = reports();
    update.spots.get_mut(1).unwrap().frequency_hz += 1;
    panel.receive(
        panel.loading.unwrap(),
        Reply::Spots(Ok(update)),
        engine.remote(),
    );
    assert!(panel.index.is_none());
    assert!(!panel.include);
    assert!(!engine.press(&mut panel, &mut app, KeyCode::Enter));
    engine.press(&mut panel, &mut app, KeyCode::Home);
    assert_eq!(panel.index, Some(0));
    panel.refresh(engine.remote());
    panel.receive(
        panel.loading.unwrap(),
        Reply::Spots(Err("failure")),
        engine.remote(),
    );
    assert!(panel.snapshot.spots.is_empty());
    assert!(engine.press(&mut panel, &mut app, KeyCode::Esc));
}
