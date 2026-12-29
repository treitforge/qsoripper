//! UI rendering — header, form, lookup panel, recent QSOs, footer, and help overlay.

mod advanced_form;
mod confirm_dialog;
mod extra_fields;
mod footer;
mod header;
mod help;
pub(crate) mod log_form;
mod lookup_panel;
mod recent_qsos;

use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph},
    Frame,
};

use crate::app::{App, View};

// Use the terminal's text and background pair for both light and dark themes.
pub(crate) const EMPHASIS: Style = Style::new().add_modifier(Modifier::BOLD);
const TITLE: Style = EMPHASIS.fg(Color::Reset);
pub(crate) const SELECTION: Style =
    Style::new().add_modifier(Modifier::REVERSED.union(Modifier::BOLD));

pub(crate) const MIN_TERMINAL_WIDTH: u16 = 80;
pub(crate) const MIN_TERMINAL_HEIGHT: u16 = 24;

pub(crate) fn help_max_scroll(terminal_height: u16) -> u16 {
    help::max_scroll(terminal_height)
}

/// Render the full TUI layout into the given frame.
pub(crate) fn render_ui(app: &App, frame: &mut Frame) {
    let area = frame.area();
    if area.width < MIN_TERMINAL_WIDTH || area.height < MIN_TERMINAL_HEIGHT {
        frame.render_widget(
            Paragraph::new(
                "Terminal too small. Resize to at least 80 columns and 24 rows. Ctrl+Q quits.",
            )
            .wrap(ratatui::widgets::Wrap { trim: true }),
            area,
        );
        return;
    }

    if let Some(review) = &app.conflict_review {
        crate::conflict::render(
            frame,
            area,
            review,
            app.pending_save.is_some(),
            app.status_message
                .as_ref()
                .map(|status| status.text.as_str()),
        );
        return;
    }

    if let Some(state) = &app.reconciliation {
        crate::reconciliation::render(frame, area, state);
        return;
    }

    if app.trash.open {
        app.trash.render(frame, area);
        return;
    }

    if app.portable.is_open() {
        app.portable.render(app, frame, area);
        return;
    }

    let chunks = Layout::vertical([
        Constraint::Length(3), // header (title + space weather + clock)
        Constraint::Length(3), // status bar
        Constraint::Length(if area.height >= 29 { 12 } else { 11 }), // log form
        Constraint::Length(if area.height >= 29 { 5 } else { 1 }), // lookup panel
        Constraint::Fill(1),   // recent QSOs (with embedded search)
        Constraint::Length(1), // footer
    ])
    .split(area);

    let header_area = chunks.first().copied().unwrap_or(area);
    let status_area = chunks.get(1).copied().unwrap_or(area);
    let form_area = chunks.get(2).copied().unwrap_or(area);
    let lookup_area = chunks.get(3).copied().unwrap_or(area);
    let recent_area = chunks.get(4).copied().unwrap_or(area);
    let footer_area = chunks.get(5).copied().unwrap_or(area);

    header::render(app, frame, header_area);
    render_status_bar(app, frame, status_area);
    if matches!(app.view, View::Advanced) {
        let advanced_area = Rect {
            x: form_area.x,
            y: form_area.y,
            width: form_area.width,
            height: footer_area.y.saturating_sub(form_area.y),
        };
        advanced_form::render(app, frame, advanced_area);
    } else {
        log_form::render(app, frame, form_area);
        lookup_panel::render(app, frame, lookup_area);
        recent_qsos::render(app, frame, recent_area);
    }
    footer::render(app, frame, footer_area);

    if matches!(app.view, View::Help) {
        help::render(frame, area, app.help_scroll);
    }

    if matches!(app.view, View::ConfirmDeleteQso) {
        confirm_dialog::render(app, frame);
    }

    if let Some(editor) = &app.extra_fields_editor {
        extra_fields::render(frame, area, editor);
    }
    if app.pending_load.is_some() || app.pending_rejected_load {
        let width = area.width.min(68);
        let height = area.height.min(7);
        let popup = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        frame.render_widget(ratatui::widgets::Clear, popup);
        frame.render_widget(Paragraph::new("Loading this QSO will replace your unsaved draft.\n\nY / Enter: Replace     N / Esc: Keep draft")
            .block(Block::bordered().title(" Replace unsaved draft? "))
            .wrap(ratatui::widgets::Wrap { trim: true }), popup);
    }
    if app.pending_rejected_discard {
        render_rejected_discard(app, frame, area);
    }
}

fn render_rejected_discard(app: &App, frame: &mut Frame, area: Rect) {
    let width = area.width.min(68);
    let height = area.height.min(7);
    let popup = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    let callsign = app
        .rejected_creates
        .first()
        .and_then(|request| request.qso.as_ref())
        .map_or("unknown", |qso| qso.worked_callsign.as_str());
    frame.render_widget(ratatui::widgets::Clear, popup);
    frame.render_widget(
        Paragraph::new(format!(
            "Discard saved draft for {callsign}?\n\nY / Enter: Discard     N / Esc: Keep draft"
        ))
        .block(Block::bordered().title(" Discard rejected draft? "))
        .wrap(ratatui::widgets::Wrap { trim: true }),
        popup,
    );
}

fn save_status(app: &App) -> Option<Line<'static>> {
    let style = EMPHASIS;
    if app.pending_save.is_some() || app.pending_create.is_some() {
        Some(Line::styled("Saving QSO...", style))
    } else if let Some(request) = app.unresolved_creates.first() {
        let callsign = request
            .qso
            .as_ref()
            .map_or("unknown", |qso| qso.worked_callsign.as_str());
        Some(Line::styled(
            format!(
                "{} UNKNOWN save(s). F9 retries {callsign}",
                app.unresolved_creates.len()
            ),
            style,
        ))
    } else if app.update_unknown.is_some() {
        Some(Line::styled(
            "QSO update UNKNOWN. Save again to check",
            style,
        ))
    } else {
        None
    }
}

/// Render the status bar (QSO log / error feedback).
fn render_status_bar(app: &App, frame: &mut Frame, area: ratatui::layout::Rect) {
    let mut block = Block::bordered()
        .title(" Status ")
        .title_style(TITLE)
        .title_bottom(Line::from(app.trash.indicator()).right_aligned())
        .border_style(Style::default().fg(Color::Cyan));

    let save = save_status(app);
    let text = if let Some(msg) = &app.status_message {
        // A lookup or rig message must not hide the save state or the retry target.
        if let Some(status) = save {
            block = block.title(status.right_aligned());
        }
        if msg.is_error {
            block = block.border_style(Style::default().fg(Color::Red));
        }
        Line::styled(msg.text.as_str(), EMPHASIS)
    } else if let Some(status) = save {
        status
    } else if app.operation_storage_error.is_some() {
        Line::from(Span::styled("Pending QSO storage unavailable", SELECTION))
    } else if !app.rejected_creates.is_empty() {
        let callsign = app
            .rejected_creates
            .first()
            .and_then(|request| request.qso.as_ref())
            .map_or("unknown", |qso| qso.worked_callsign.as_str());
        Line::from(Span::styled(
            format!(
                "{} rejected draft(s). F9 restore {callsign}, F12 discard",
                app.rejected_creates.len()
            ),
            EMPHASIS,
        ))
    } else if let Some(notice) = &app.create_notice {
        Line::from(Span::styled(notice, EMPHASIS))
    } else {
        Line::raw("Ready")
    };

    frame.render_widget(Paragraph::new(text).block(block), area);
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use ratatui::{backend::TestBackend, Terminal};

    use crate::app::{App, CallsignInfo, RecentQso, RigInfo, RigStatus, SpaceWeatherInfo, View};
    use crate::form::AdvancedTab;

    fn make_terminal() -> Terminal<TestBackend> {
        let backend = TestBackend::new(120, 40);
        Terminal::new(backend).unwrap()
    }

    fn make_app() -> App {
        App::new("http://localhost:50051".to_string())
    }

    #[test]
    fn lookup_error_does_not_hide_a_save_in_progress() {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let mut app = make_app();
        app.pending_save = Some((app.form.clone(), None, app.draft_generation));
        app.set_error("Callsign lookup failed");

        terminal
            .draw(|frame| super::render_ui(&app, frame))
            .unwrap();
        let screen = screen_text(&terminal);
        assert!(screen.contains("Saving QSO"));
        assert!(screen.contains("Callsign lookup failed"));
    }

    #[test]
    fn unknown_save_shows_the_retry_target_at_minimum_width() {
        use qsoripper_core::proto::qsoripper::{domain::QsoRecord, services::LogQsoOnceRequest};
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let mut app = make_app();
        app.unresolved_creates.push(LogQsoOnceRequest {
            qso: Some(QsoRecord {
                worked_callsign: "K1TEST".into(),
                ..Default::default()
            }),
            ..Default::default()
        });
        terminal
            .draw(|frame| super::render_ui(&app, frame))
            .unwrap();
        let screen = screen_text(&terminal);
        assert!(screen.contains("UNKNOWN save"));
        assert!(screen.contains("F9 retries K1TEST"));

        app.set_error("Callsign lookup failed");
        terminal
            .draw(|frame| super::render_ui(&app, frame))
            .unwrap();
        let screen = screen_text(&terminal);
        assert!(screen.contains("Callsign lookup failed"));
        assert!(screen.contains("F9 retries K1TEST"));
    }

    #[test]
    fn structured_extra_editor_renders_on_small_and_large_terminals() {
        for (width, height) in [(80, 24), (120, 40)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let mut app = make_app();
            app.extra_fields_editor = Some(crate::extra_fields::ExtraFieldsEditor::new(
                &std::collections::HashMap::from([("APP_TEST".into(), "one\ntwo".into())]),
            ));
            terminal
                .draw(|frame| super::render_ui(&app, frame))
                .unwrap();
            let screen = screen_text(&terminal);
            assert!(screen.contains("Extra fields"));
            assert!(screen.contains("Ctrl+N Add"));
            assert!(screen.contains("Ctrl+S Apply"));
            assert!(screen.contains("APP_TEST"));
        }
    }

    fn screen_text(terminal: &Terminal<TestBackend>) -> String {
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect()
    }

    #[test]
    fn standard_terminal_shows_recent_qsos() {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let mut app = make_app();
        app.recent_qsos.push(make_qso("id", "K7ABC"));
        app.lookup_result = Some(CallsignInfo {
            callsign: "W1AW".into(),
            name: Some("Hiram".into()),
            qth: None,
            grid: Some("FN31".into()),
            country: None,
            cq_zone: None,
            dxcc: None,
        });
        terminal
            .draw(|frame| super::render_ui(&app, frame))
            .unwrap();
        assert!(screen_text(&terminal).contains("K7ABC"));
        assert!(screen_text(&terminal).contains("Hiram"));
    }

    #[test]
    fn small_terminal_shows_resize_warning() {
        let mut terminal = Terminal::new(TestBackend::new(79, 23)).unwrap();
        let app = make_app();
        terminal
            .draw(|frame| super::render_ui(&app, frame))
            .unwrap();
        assert!(screen_text(&terminal).contains("Terminal too small"));
    }

    #[test]
    fn help_scroll_reaches_last_section_at_standard_size() {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let mut app = make_app();
        app.view = View::Help;
        app.help_scroll = u16::MAX;
        terminal
            .draw(|frame| super::render_ui(&app, frame))
            .unwrap();
        assert!(screen_text(&terminal).contains("Review a purge"));
    }

    #[test]
    fn advanced_card_scrolls_to_focused_field() {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let mut app = make_app();
        app.view = View::Advanced;
        app.form.advanced_tab = AdvancedTab::Core;
        app.form.focused = crate::form::Field::Notes;
        app.form.notes = "visible-note".to_string();
        terminal
            .draw(|frame| super::render_ui(&app, frame))
            .unwrap();
        assert!(screen_text(&terminal).contains("visible-note"));
    }

    fn make_qso(id: &str, callsign: &str) -> RecentQso {
        use qsoripper_core::proto::qsoripper::domain::QsoRecord;
        RecentQso {
            local_id: id.to_string(),
            date: "2026-07-08".to_string(),
            utc: "14:32".to_string(),
            callsign: callsign.to_string(),
            band: "20M".to_string(),
            mode: "SSB".to_string(),
            rst_sent: "59".to_string(),
            rst_rcvd: "59".to_string(),
            country: Some("United States".to_string()),
            grid: Some("CN87".to_string()),
            name: Some("John Smith".to_string()),
            source_record: QsoRecord {
                local_id: id.to_string(),
                worked_callsign: callsign.to_string(),
                ..Default::default()
            },
        }
    }

    #[test]
    fn text_uses_terminal_contrast_and_selection_survives_without_colors() {
        use ratatui::style::{Color, Modifier};

        for (width, height) in [(80, 24), (120, 36)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let mut app = make_app();
            app.form.callsign = "W1AW".into();
            app.form.field_selected = true;
            app.recent_qsos.push(make_qso("id", "K7ABC"));
            app.set_error("Check the callsign");
            for view in [
                View::LogEntry,
                View::Advanced,
                View::Help,
                View::ConfirmDeleteQso,
            ] {
                app.view = view;
                terminal
                    .draw(|frame| super::render_ui(&app, frame))
                    .unwrap();
                let cells = &terminal.backend().buffer().content;
                for cell in cells.iter().filter(|cell| {
                    cell.bg == Color::Reset && cell.symbol().chars().any(char::is_alphanumeric)
                }) {
                    assert_eq!(cell.fg, Color::Reset, "unpaired color on {}", cell.symbol());
                }
                if matches!(app.view, View::LogEntry | View::Advanced) {
                    assert!(cells.iter().any(|cell| {
                        cell.symbol() == "W" && cell.modifier.contains(Modifier::REVERSED)
                    }));
                }
            }
        }
    }

    #[test]
    fn hints_follow_visible_actions_in_both_layouts() {
        for (width, height) in [(80, 24), (120, 36)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let mut app = make_app();
            app.editing_local_id = Some("saved".into());
            let mut draw = |app: &App| {
                terminal.draw(|f| super::render_ui(app, f)).unwrap();
                screen_text(&terminal)
            };
            let edit = draw(&app);
            assert!(edit.contains("F10 Update"));
            assert!(!edit.contains("F10 Log"));
            app.view = View::Advanced;
            let advanced = draw(&app);
            assert!(!advanced.contains("F3 List"));
            assert!(!advanced.contains("F4 Find"));
            app.view = View::LogEntry;
            app.qso_list_focused = true;
            let list = draw(&app);
            assert!(list.contains("F4 Find"));
            assert!(!list.contains("F10"));
            app.qso_list_focused = false;
            app.search_focused = true;
            let search = draw(&app);
            assert!(search.contains("Enter List"));
            assert!(!search.contains("F10"));
        }
    }

    #[test]
    fn historical_lookup_prompt_is_visible_at_both_sizes() {
        for (width, height) in [(80, 24), (120, 36)] {
            for view in [View::LogEntry, View::Advanced] {
                let mut app = make_app();
                app.view = view;
                app.form.callsign = "W1AW".into();
                app.editing_local_id = Some("saved".into());
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                terminal
                    .draw(|frame| super::render_ui(&app, frame))
                    .unwrap();
                let text = screen_text(&terminal);
                assert!(text.contains("Ctrl+L"), "{width}: {text}");
                assert!(!text.contains("Looking up"));
            }
        }
    }

    #[test]
    fn render_log_entry_view() {
        let mut terminal = make_terminal();
        let app = make_app();
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_log_entry_editing_mode() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.editing_local_id = Some("qso-id-123".to_string());
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_advanced_core_tab() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.view = View::Advanced;
        app.form.advanced_tab = AdvancedTab::Core;
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_advanced_lookup_tab() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.view = View::Advanced;
        app.form.advanced_tab = AdvancedTab::Lookup;
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_unverified_imported_grid_until_changed() {
        use qsoripper_core::proto::qsoripper::domain::QsoRecord;
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.view = View::Advanced;
        app.form.advanced_tab = AdvancedTab::Lookup;
        app.form.worked_grid = "FN31".into();
        app.editing_source_record = Some(QsoRecord {
            worked_grid: Some("FN31".into()),
            worked_grid_unverified: true,
            ..Default::default()
        });
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
        assert!(screen_text(&terminal).contains("Grid unverified"));
        app.form.worked_grid = "EN80".into();
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
        assert!(!screen_text(&terminal).contains("Grid unverified"));
    }

    #[test]
    fn render_advanced_station_tab() {
        let mut app = make_app();
        app.view = View::Advanced;
        app.form.advanced_tab = AdvancedTab::Station;
        for size in [(80, 24), (120, 36)] {
            let mut terminal = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
            for saved in [false, true] {
                app.editing_local_id = saved.then(|| "qso".into());
                app.form.snapshot_grid = if saved { "CN87".into() } else { String::new() };
                terminal.draw(|f| super::render_ui(&app, f)).unwrap();
                let screen = screen_text(&terminal);
                assert!(
                    screen.contains("Read-only. For new QSOs, open Settings (Ctrl+,) in the GUI.")
                );
                assert_eq!(screen.contains("CN87"), saved);
            }
        }
    }

    #[test]
    fn render_advanced_contest_tab() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.view = View::Advanced;
        app.form.advanced_tab = AdvancedTab::Contest;
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_advanced_metadata_tab() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.view = View::Advanced;
        app.form.advanced_tab = AdvancedTab::Metadata;
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_help_view() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.view = View::Help;
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_confirm_delete_view_no_candidate() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.view = View::ConfirmDeleteQso;
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_confirm_delete_view_with_candidate() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.recent_qsos.push(make_qso("del-id", "K7ABC"));
        app.view = View::ConfirmDeleteQso;
        app.delete_candidate_id = Some("del-id".to_string());
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_with_status_message() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.set_status("QSO logged: K7ABC");
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_with_error_message() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.set_error("Connection refused");
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_with_space_weather_data() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.space_weather = Some(SpaceWeatherInfo {
            k_index: Some(3.5),
            solar_flux: Some(145.2),
            sunspot_number: Some(87),
        });
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_without_space_weather() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.space_weather = None;
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_with_recent_qsos_and_selection() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.recent_qsos.push(make_qso("1", "K7ABC"));
        app.recent_qsos.push(make_qso("2", "W1XYZ"));
        app.qso_selected = Some(0);
        app.qso_list_focused = true;
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_with_search_focused() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.search_focused = true;
        app.search_text = "K7".to_string();
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_with_lookup_result() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.lookup_result = Some(CallsignInfo {
            callsign: "K7ABC".to_string(),
            name: Some("John Smith".to_string()),
            qth: Some("Seattle WA".to_string()),
            grid: Some("CN87".to_string()),
            country: Some("United States".to_string()),
            cq_zone: Some(3),
            dxcc: Some(291),
        });
        app.form.callsign = "K7ABC".to_string();
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_with_lookup_result_no_optional_fields() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.lookup_result = Some(CallsignInfo {
            callsign: "K7ABC".to_string(),
            name: None,
            qth: None,
            grid: None,
            country: None,
            cq_zone: None,
            dxcc: None,
        });
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_advanced_with_focused_callsign_selected() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.view = View::Advanced;
        app.form.advanced_tab = AdvancedTab::Core;
        app.form.field_selected = true;
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_with_qso_timer_active() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.qso_timer_active = true;
        app.form.callsign = "K7ABC".to_string();
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_small_terminal() {
        let backend = TestBackend::new(40, 15);
        let mut terminal = Terminal::new(backend).unwrap();
        let app = make_app();
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_with_rig_connected() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.rig_info = Some(RigInfo {
            frequency_display: "14.225.000 MHz".to_string(),
            frequency_hz: 14_225_000,
            band: Some("20M".to_string()),
            mode: Some("SSB".to_string()),
            submode: None,
            frequency_rx_hz: None,
            band_rx: None,
            tx_power_watts: None,
            status: RigStatus::Connected,
            error_message: None,
        });
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_with_rig_disconnected() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.rig_info = Some(RigInfo {
            frequency_display: String::new(),
            frequency_hz: 0,
            band: None,
            mode: None,
            submode: None,
            frequency_rx_hz: None,
            band_rx: None,
            tx_power_watts: None,
            status: RigStatus::Disconnected,
            error_message: None,
        });
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_with_rig_error() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.rig_info = Some(RigInfo {
            frequency_display: String::new(),
            frequency_hz: 0,
            band: None,
            mode: None,
            submode: None,
            frequency_rx_hz: None,
            band_rx: None,
            tx_power_watts: None,
            status: RigStatus::Error,
            error_message: Some("connection refused".to_string()),
        });
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }

    #[test]
    fn render_with_rig_disabled() {
        let mut terminal = make_terminal();
        let mut app = make_app();
        app.rig_control_enabled = false;
        terminal.draw(|f| super::render_ui(&app, f)).unwrap();
    }
}
