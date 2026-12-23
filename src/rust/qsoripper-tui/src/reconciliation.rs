//! Manual reconciliation of uncertain remote uploads.

use crossterm::event::{KeyCode, KeyEvent};
use qsoripper_core::proto::qsoripper::services::{
    RemoteUploadProvider, ResolveUnresolvedUploadRequest, UnresolvedUpload, UnresolvedUploadState,
    UploadReconciliationAction,
};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, Wrap},
    Frame,
};

#[derive(Clone, PartialEq, Eq)]
enum Phase {
    List,
    QrzId(String),
    Confirm(UploadReconciliationAction, Option<String>),
}

#[derive(Debug, PartialEq)]
pub(crate) enum Action {
    None,
    Close,
    Refresh,
    Resolve(ResolveUnresolvedUploadRequest),
}

pub(crate) struct Reconciliation {
    pub(crate) session: u64,
    pub(crate) logbook_id: Option<String>,
    pub(crate) uploads: Vec<UnresolvedUpload>,
    pub(crate) selected: usize,
    pub(crate) busy: bool,
    pub(crate) trusted: bool,
    pub(crate) message: String,
    phase: Phase,
}

impl Reconciliation {
    pub(crate) fn new(session: u64) -> Self {
        Self {
            session,
            logbook_id: None,
            uploads: Vec::new(),
            selected: 0,
            busy: true,
            trusted: false,
            message: "Loading unresolved uploads...".into(),
            phase: Phase::List,
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "all reconciliation key states are routed together"
    )]
    pub(crate) fn key(&mut self, key: KeyEvent) -> Action {
        if self.busy {
            return if key.code == KeyCode::Esc {
                Action::Close
            } else {
                Action::None
            };
        }
        match &mut self.phase {
            Phase::QrzId(value) => match key.code {
                KeyCode::Esc => self.phase = Phase::List,
                KeyCode::Backspace => {
                    value.pop();
                }
                KeyCode::Char(ch)
                    if !ch.is_control()
                        && !key.modifiers.intersects(
                            crossterm::event::KeyModifiers::CONTROL
                                | crossterm::event::KeyModifiers::ALT,
                        )
                        && value.len() < 128 =>
                {
                    value.push(ch);
                }
                KeyCode::Enter if !value.trim().is_empty() => {
                    self.phase = Phase::Confirm(
                        UploadReconciliationAction::AlreadyUploaded,
                        Some(value.trim().to_string()),
                    );
                }
                KeyCode::Enter => self.message = "Enter the QRZ LOGID from the remote log.".into(),
                _ => {}
            },
            Phase::Confirm(action, logid) => match key.code {
                KeyCode::Esc | KeyCode::Char('n' | 'N') => {
                    self.phase = Phase::List;
                    self.message.clear();
                }
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                    let Some(upload) = self.uploads.get(self.selected) else {
                        return Action::None;
                    };
                    let Some(logbook_id) = self.logbook_id.clone() else {
                        return Action::None;
                    };
                    let request = ResolveUnresolvedUploadRequest {
                        expected_logbook_id: logbook_id,
                        local_id: upload.local_id.clone(),
                        provider: upload.provider,
                        expected_revision: upload.revision.clone(),
                        action: i32::from(*action),
                        qrz_logid: logid.clone(),
                    };
                    self.busy = true;
                    self.message = "Recording your decision...".into();
                    return Action::Resolve(request);
                }
                _ => {}
            },
            Phase::List => match key.code {
                KeyCode::Esc | KeyCode::F(11) => return Action::Close,
                KeyCode::Up => self.selected = self.selected.saturating_sub(1),
                KeyCode::Down => {
                    self.selected = self
                        .selected
                        .saturating_add(1)
                        .min(self.uploads.len().saturating_sub(1));
                }
                KeyCode::Char('r' | 'R') => {
                    self.busy = true;
                    self.message = "Refreshing...".into();
                    return Action::Refresh;
                }
                KeyCode::Char('a' | 'A' | 'n' | 'N') => {
                    if !self.trusted {
                        self.message = "Refresh the upload list before choosing an action.".into();
                        return Action::None;
                    }
                    let Some(upload) = self.uploads.get(self.selected) else {
                        return Action::None;
                    };
                    if UnresolvedUploadState::try_from(upload.state)
                        != Ok(UnresolvedUploadState::Unknown)
                    {
                        self.message =
                            "Upload is in progress or its state is unsupported. Refresh later."
                                .into();
                    } else if upload.revision.is_empty()
                        || upload.local_id.is_empty()
                        || upload.attempted_qso.is_none()
                        || self.logbook_id.is_none()
                    {
                        self.message =
                            "Upload details are incomplete. Refresh before deciding.".into();
                    } else if !matches!(
                        RemoteUploadProvider::try_from(upload.provider),
                        Ok(RemoteUploadProvider::Qrz | RemoteUploadProvider::Lotw)
                    ) {
                        self.message = "This provider is not supported.".into();
                    } else if matches!(key.code, KeyCode::Char('n' | 'N')) {
                        self.phase = Phase::Confirm(
                            UploadReconciliationAction::VerifiedNotUploadedAllowRetry,
                            None,
                        );
                        self.message.clear();
                    } else if RemoteUploadProvider::try_from(upload.provider)
                        == Ok(RemoteUploadProvider::Qrz)
                    {
                        self.phase = Phase::QrzId(String::new());
                        self.message.clear();
                    } else {
                        self.phase =
                            Phase::Confirm(UploadReconciliationAction::AlreadyUploaded, None);
                        self.message.clear();
                    }
                }
                _ => {}
            },
        }
        Action::None
    }

    pub(crate) fn listed(&mut self, id: String, uploads: Vec<UnresolvedUpload>) {
        self.logbook_id = Some(id);
        self.uploads = uploads;
        self.selected = self.selected.min(self.uploads.len().saturating_sub(1));
        self.busy = false;
        self.trusted = true;
        self.phase = Phase::List;
        self.message = if self.uploads.is_empty() {
            "No unresolved uploads.".into()
        } else {
            String::new()
        };
    }

    pub(crate) fn failed(&mut self, error: String) {
        self.busy = false;
        self.trusted = false;
        self.phase = Phase::List;
        self.message = error;
    }
}

pub(crate) fn render(frame: &mut Frame, area: Rect, state: &Reconciliation) {
    frame.render_widget(Clear, area);
    let block = Block::bordered().title(" Unresolved uploads - F11 / Esc closes ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let chunks = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(4),
        Constraint::Length(9),
        Constraint::Length(3),
    ])
    .split(inner);
    let intro_area = chunks.first().copied().unwrap_or(inner);
    let list_area = chunks.get(1).copied().unwrap_or(inner);
    let detail_area = chunks.get(2).copied().unwrap_or(inner);
    let footer_area = chunks.get(3).copied().unwrap_or(inner);
    frame.render_widget(
        Paragraph::new("Check the remote log before choosing an action. No upload is sent here.")
            .wrap(Wrap { trim: true }),
        intro_area,
    );
    let height = usize::from(list_area.height.saturating_sub(2));
    let first = state.selected.saturating_sub(height.saturating_sub(1));
    let rows: Vec<Line> = state
        .uploads
        .iter()
        .enumerate()
        .skip(first)
        .take(height)
        .map(|(index, upload)| {
            let provider = provider_label(upload.provider);
            let callsign = upload
                .attempted_qso
                .as_ref()
                .map_or("<unavailable>", |qso| qso.worked_callsign.as_str());
            let status = match UnresolvedUploadState::try_from(upload.state) {
                Ok(UnresolvedUploadState::Unknown) => "UNKNOWN",
                Ok(UnresolvedUploadState::InFlight) => "IN PROGRESS",
                _ => "UNSUPPORTED",
            };
            let style = if index == state.selected {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            Line::from(Span::styled(
                format!(
                    "{} {provider:5} {callsign:16} {status}",
                    if index == state.selected { ">" } else { " " }
                ),
                style,
            ))
        })
        .collect();
    frame.render_widget(
        Paragraph::new(rows).block(Block::bordered().title(" Uploads ")),
        list_area,
    );
    let details = selected_details(state);
    frame.render_widget(
        Paragraph::new(details)
            .block(Block::bordered().title(" Selected upload "))
            .wrap(Wrap { trim: true }),
        detail_area,
    );
    let instruction = match &state.phase {
        Phase::List => {
            "Up/Down select  A already uploaded  N verified absent  R refresh  Esc close"
                .to_string()
        }
        Phase::QrzId(id) => format!("Enter QRZ LOGID: {id}\nEnter continues  Esc cancels"),
        Phase::Confirm(UploadReconciliationAction::AlreadyUploaded, _) => {
            "You checked the remote log and found this upload. Confirm? Y / N".into()
        }
        Phase::Confirm(_, _) => {
            "Verified absent? A later sync may retry automatically. Y / N".into()
        }
    };
    let footer = if state.message.is_empty() {
        instruction
    } else {
        format!("{}\n{instruction}", state.message)
    };
    frame.render_widget(
        Paragraph::new(footer).wrap(Wrap { trim: true }),
        footer_area,
    );
}

fn provider_label(provider: i32) -> &'static str {
    match RemoteUploadProvider::try_from(provider) {
        Ok(RemoteUploadProvider::Qrz) => "QRZ",
        Ok(RemoteUploadProvider::Lotw) => "LoTW",
        _ => "Other",
    }
}

fn selected_details(state: &Reconciliation) -> String {
    let Some(upload) = state.uploads.get(state.selected) else {
        return "No upload selected.".into();
    };
    let Some(qso) = &upload.attempted_qso else {
        return "QSO details are unavailable.".into();
    };
    let band = qsoripper_core::proto::qsoripper::domain::Band::try_from(qso.band)
        .ok()
        .and_then(qsoripper_core::domain::band::band_to_adif)
        .unwrap_or("?");
    let mode = qsoripper_core::proto::qsoripper::domain::Mode::try_from(qso.mode)
        .ok()
        .and_then(qsoripper_core::domain::mode::mode_to_adif)
        .unwrap_or("?");
    let when = qso
        .utc_timestamp
        .as_ref()
        .and_then(qsoripper_core::utc::from_timestamp)
        .map(qsoripper_core::utc::format_datetime)
        .unwrap_or_default();
    let attempted = upload
        .attempted_at
        .as_ref()
        .and_then(qsoripper_core::utc::from_timestamp)
        .map(qsoripper_core::utc::format_datetime)
        .unwrap_or_default();
    let frequency = qso
        .frequency_hz
        .map(crate::grpc::format_frequency_mhz)
        .unwrap_or_default();
    let clarification =
        if RemoteUploadProvider::try_from(upload.provider) == Ok(RemoteUploadProvider::Lotw) {
            "LoTW uploaded does not mean confirmed."
        } else {
            "QRZ uploaded requires its LOGID."
        };
    format!("{}  {}  {}  {} MHz\nQSO UTC: {when}\nAttempt UTC: {attempted}\nQSO ID: {}\n{clarification}", qso.worked_callsign, band, mode, frequency, upload.local_id)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::default_trait_access, clippy::panic)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn test_upload(
        state: UnresolvedUploadState,
        provider: RemoteUploadProvider,
    ) -> UnresolvedUpload {
        UnresolvedUpload {
            local_id: "local-id".into(),
            provider: i32::from(provider),
            revision: "revision".into(),
            state: i32::from(state),
            attempted_qso: Some(Default::default()),
            ..Default::default()
        }
    }

    #[test]
    fn inflight_upload_cannot_be_resolved() {
        let mut state = Reconciliation::new(1);
        state.uploads.push(test_upload(
            UnresolvedUploadState::InFlight,
            RemoteUploadProvider::Qrz,
        ));
        state.busy = false;
        state.trusted = true;
        assert_eq!(
            state.key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)),
            Action::None
        );
        assert!(state.message.contains("progress"));
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ready(provider: RemoteUploadProvider) -> Reconciliation {
        let mut state = Reconciliation::new(3);
        state.listed(
            "book-id".into(),
            vec![test_upload(UnresolvedUploadState::Unknown, provider)],
        );
        state
    }

    #[test]
    fn qrz_confirmation_requires_verified_logid_and_preserves_revision() {
        let mut state = ready(RemoteUploadProvider::Qrz);
        assert_eq!(state.key(key(KeyCode::Char('a'))), Action::None);
        assert_eq!(state.key(key(KeyCode::Enter)), Action::None);
        assert!(state.message.contains("LOGID"));
        for ch in "4321".chars() {
            assert_eq!(state.key(key(KeyCode::Char(ch))), Action::None);
        }
        assert_eq!(state.key(key(KeyCode::Enter)), Action::None);
        let Action::Resolve(request) = state.key(key(KeyCode::Char('y'))) else {
            panic!("expected resolution");
        };
        assert_eq!(request.expected_logbook_id, "book-id");
        assert_eq!(request.expected_revision, "revision");
        assert_eq!(request.local_id, "local-id");
        assert_eq!(request.qrz_logid.as_deref(), Some("4321"));
        assert_eq!(
            request.action,
            i32::from(UploadReconciliationAction::AlreadyUploaded)
        );
    }

    #[test]
    fn absent_confirmation_only_permits_later_retry_and_cancel_sends_nothing() {
        let mut state = ready(RemoteUploadProvider::Lotw);
        assert_eq!(state.key(key(KeyCode::Char('n'))), Action::None);
        assert_eq!(state.key(key(KeyCode::Esc)), Action::None);
        assert_eq!(state.key(key(KeyCode::Char('n'))), Action::None);
        let Action::Resolve(request) = state.key(key(KeyCode::Char('y'))) else {
            panic!("expected resolution");
        };
        assert_eq!(
            request.action,
            i32::from(UploadReconciliationAction::VerifiedNotUploadedAllowRetry)
        );
        assert!(request.qrz_logid.is_none());
    }

    #[test]
    fn lotw_uploaded_confirmation_records_uploaded_not_confirmed() {
        let mut state = ready(RemoteUploadProvider::Lotw);
        assert_eq!(state.key(key(KeyCode::Char('a'))), Action::None);
        let Action::Resolve(request) = state.key(key(KeyCode::Char('y'))) else {
            panic!("expected resolution");
        };
        assert_eq!(
            request.action,
            i32::from(UploadReconciliationAction::AlreadyUploaded)
        );
        assert_eq!(request.provider, i32::from(RemoteUploadProvider::Lotw));
        assert!(request.qrz_logid.is_none());
    }

    #[test]
    fn stale_or_unknown_result_requires_refresh_before_a_new_decision() {
        let mut state = ready(RemoteUploadProvider::Lotw);
        state.failed("Upload changed. Press R to refresh.".into());
        assert_eq!(state.key(key(KeyCode::Char('a'))), Action::None);
        assert!(state.message.contains("Refresh"));
        assert_eq!(state.key(key(KeyCode::Char('r'))), Action::Refresh);
    }

    #[test]
    fn terminal_capture_shows_context_and_controls_at_minimum_size() {
        let mut state = ready(RemoteUploadProvider::Lotw);
        let upload = state.uploads.first_mut().unwrap();
        upload.attempted_qso.as_mut().unwrap().worked_callsign = "K1TEST".into();
        upload.attempted_qso.as_mut().unwrap().frequency_hz = Some(14_225_100);
        upload.attempted_qso.as_mut().unwrap().band =
            i32::from(qsoripper_core::proto::qsoripper::domain::Band::Band20m);
        upload.attempted_qso.as_mut().unwrap().mode =
            i32::from(qsoripper_core::proto::qsoripper::domain::Mode::Ssb);
        let time = qsoripper_core::utc::parse_date("2026-12-03")
            .unwrap()
            .with_time(qsoripper_core::utc::parse_minutes("23:59").unwrap())
            .assume_utc();
        upload.attempted_qso.as_mut().unwrap().utc_timestamp =
            Some(qsoripper_core::utc::to_timestamp(time));
        upload.attempted_at = Some(qsoripper_core::utc::to_timestamp(time));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| render(frame, frame.area(), &state))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let mut lines = Vec::new();
        for y in 0..24 {
            let mut line = String::new();
            for x in 0..80 {
                line.push_str(buffer[(x, y)].symbol());
            }
            lines.push(line);
        }
        let capture = lines.join("\n");
        assert!(capture.contains("K1TEST"));
        assert!(capture.contains("UNKNOWN"));
        assert!(capture.contains("LoTW uploaded does not mean confirmed"));
        assert!(capture.contains("A already uploaded"));
        if let Some(path) = std::env::var_os("QSORIPPER_TUI_CAPTURE_PATH") {
            std::fs::write(path, capture).unwrap();
        }
    }
}
