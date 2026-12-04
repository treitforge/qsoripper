//! Recent QSOs history panel with embedded search / filter bar.

use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Cell, HighlightSpacing, Paragraph, Row, Table, TableState},
    Frame,
};

use crate::app::App;

/// Render the recent QSOs panel (with optional embedded search row) into `area`.
pub(super) fn render(app: &App, frame: &mut Frame, area: Rect) {
    let filtered = (!app.search_text.is_empty()).then(|| app.filtered_qso_indices());
    let show_search = app.search_focused || !app.search_text.is_empty();

    let border_color = if app.search_focused {
        Color::Magenta
    } else if app.qso_list_focused {
        Color::Yellow
    } else {
        Color::Cyan
    };

    let total = app.recent_qsos.len();
    let matched = filtered.as_ref().map_or(total, |indices| indices.len());
    let count_str = if app.search_text.is_empty() {
        format!("{total} QSOs")
    } else {
        format!("{matched}/{total}")
    };

    let title = if app.qso_list_focused {
        let selected_call = app
            .qso_selected
            .and_then(|index| {
                let source_index = if let Some(indices) = filtered.as_ref() {
                    indices.get(index).copied()?
                } else {
                    index
                };
                app.recent_qsos
                    .get(source_index)
                    .map(|qso| qso.callsign.as_str())
            })
            .unwrap_or("");
        format!(" QSOs  {count_str}  {selected_call}  \u{2191}\u{2193} navigate  Enter load  F2 card  D delete  Esc exit ")
    } else if app.search_focused {
        format!(" QSOs  {count_str}  Esc clear  \u{2193}/Enter\u{2192}list ")
    } else if !app.search_text.is_empty() {
        format!(" QSOs  {count_str}  F4 edit filter  F3 focus ")
    } else {
        format!(" QSOs  {count_str}  F3 focus  F4 search ")
    };

    let block = Block::bordered()
        .title(title)
        .border_style(Style::default().fg(border_color));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let (search_area, table_area) = if show_search && inner.height > 2 {
        let split = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).split(inner);
        (
            split.first().copied(),
            split.get(1).copied().unwrap_or(inner),
        )
    } else {
        (None, inner)
    };

    if let Some(sa) = search_area {
        render_search_row(app, frame, sa);
    }

    let selected = app.qso_list_focused.then_some(app.qso_selected).flatten();
    let visible_count = usize::from(table_area.height.saturating_sub(1));
    let start = visible_start(selected, visible_count);
    let visible: Vec<_> = if let Some(filtered) = filtered.as_ref() {
        filtered
            .iter()
            .skip(start)
            .take(visible_count)
            .filter_map(|index| app.recent_qsos.get(*index))
            .collect()
    } else {
        app.recent_qsos
            .iter()
            .skip(start)
            .take(visible_count)
            .collect()
    };
    render_table(app, &visible, start, frame, table_area);
}

fn visible_start(selected: Option<usize>, visible_count: usize) -> usize {
    selected
        .unwrap_or_default()
        .saturating_sub(visible_count.saturating_sub(1))
}

fn render_search_row(app: &App, frame: &mut Frame, area: Rect) {
    use unicode_width::UnicodeWidthChar;
    let max_text = usize::from(area.width).saturating_sub(9);
    let chars: Vec<char> = app.search_text.chars().collect();
    let cursor = app.search_cursor.min(chars.len());
    let mut start = 0;
    let mut width_before: usize = chars
        .iter()
        .take(cursor)
        .map(|ch| ch.width().unwrap_or(0))
        .sum();
    while width_before > max_text {
        if let Some(ch) = chars.get(start) {
            width_before = width_before.saturating_sub(ch.width().unwrap_or(0));
        }
        start += 1;
    }
    let mut width = 0;
    let mut before = String::new();
    let mut after = String::new();
    for (index, ch) in chars.iter().enumerate().skip(start) {
        let next = width + ch.width().unwrap_or(0);
        if next > max_text {
            break;
        }
        width = next;
        if index < cursor {
            before.push(*ch);
        } else {
            after.push(*ch);
        }
    }

    let mut spans = vec![
        Span::styled("Search: ", Style::default().fg(Color::Magenta)),
        Span::styled(
            before,
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if app.search_focused {
        spans.push(Span::styled("|", Style::default().fg(Color::Yellow)));
    }
    spans.push(Span::styled(
        after,
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    ));

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

#[expect(
    clippy::too_many_lines,
    reason = "table layout and rendering are kept together"
)]
fn render_table(
    app: &App,
    filtered: &[&crate::app::RecentQso],
    start: usize,
    frame: &mut Frame,
    area: Rect,
) {
    let callsign_cap = if area.width < 98 { 16 } else { 24 };
    let callsign_min = if area.width < 98 { 9 } else { 10 };
    let callsign_width = filtered
        .iter()
        .map(|qso| qso.callsign.chars().count())
        .max()
        .unwrap_or_default()
        .clamp(callsign_min, callsign_cap);
    let header_cells = [
        "Date",
        "UTC",
        "Callsign",
        "Band",
        "Mode",
        "RST\u{2191}",
        "RST\u{2193}",
        "Country",
        "Grid",
        "Comment",
    ]
    .iter()
    .map(|h| {
        Cell::from(*h).style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
    });

    let header = Row::new(header_cells).height(1);

    let rows = filtered.iter().enumerate().map(|(i, qso)| {
        let row_style = if (i + start) % 2 == 0 {
            Style::default().fg(Color::White)
        } else {
            Style::default().fg(Color::Gray)
        };
        Row::new(vec![
            Cell::from(qso.date.as_str()),
            Cell::from(qso.utc.as_str()),
            Cell::from(visible_callsign(&qso.callsign, callsign_width)).style(
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
            Cell::from(qso.band.as_str()),
            Cell::from(qso.mode.as_str()),
            Cell::from(qso.rst_sent.as_str()),
            Cell::from(qso.rst_rcvd.as_str()),
            Cell::from(qso.country.as_deref().unwrap_or("")),
            Cell::from(qso.grid.as_deref().unwrap_or("")),
            Cell::from(qso.source_record.comment.as_deref().unwrap_or("")),
        ])
        .style(row_style)
        .height(1)
    });

    let wide_widths = [
        Constraint::Length(10),
        Constraint::Length(5),
        Constraint::Length(u16::try_from(callsign_width).unwrap_or(24)),
        Constraint::Length(5),
        Constraint::Length(6),
        Constraint::Length(5),
        Constraint::Length(5),
        Constraint::Length(14),
        Constraint::Length(7),
        Constraint::Fill(1),
    ];
    let compact_widths = [
        Constraint::Length(10),
        Constraint::Length(5),
        Constraint::Length(u16::try_from(callsign_width).unwrap_or(16)),
        Constraint::Length(4),
        Constraint::Length(5),
        Constraint::Length(4),
        Constraint::Length(4),
        Constraint::Length(8),
        Constraint::Length(6),
        Constraint::Fill(1),
    ];
    let widths = if area.width < 98 {
        compact_widths
    } else {
        wide_widths
    };

    let highlight_style = if app.qso_list_focused {
        Style::default()
            .fg(Color::Black)
            .bg(Color::Yellow)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().add_modifier(Modifier::BOLD)
    };

    let table = Table::new(rows, widths)
        .header(header)
        .highlight_symbol("> ")
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(highlight_style);

    let mut state = TableState::default();
    state.select(if app.qso_list_focused {
        app.qso_selected
            .and_then(|selected| selected.checked_sub(start))
    } else {
        None
    });

    frame.render_stateful_widget(table, area, &mut state);
}

fn visible_callsign(callsign: &str, width: usize) -> String {
    if callsign.chars().count() <= width {
        return callsign.to_string();
    }
    let mut text: String = callsign.chars().take(width.saturating_sub(1)).collect();
    text.push('…');
    text
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use ratatui::{backend::TestBackend, Terminal};

    use qsoripper_core::proto::qsoripper::domain::QsoRecord;

    use super::render;
    use crate::app::{App, RecentQso};

    fn screen_text(terminal: &Terminal<TestBackend>) -> String {
        let buffer = terminal.backend().buffer();
        let mut out = String::new();

        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                out.push_str(buffer[(x, y)].symbol());
            }
            out.push('\n');
        }

        out
    }

    fn sample_qso(callsign: &str, comment: &str) -> RecentQso {
        RecentQso {
            local_id: callsign.to_string(),
            date: "2026-07-08".to_string(),
            utc: "14:32".to_string(),
            callsign: callsign.to_string(),
            band: "20M".to_string(),
            mode: "SSB".to_string(),
            rst_sent: "59".to_string(),
            rst_rcvd: "59".to_string(),
            country: Some("United States".to_string()),
            grid: Some("CN87".to_string()),
            name: None,
            source_record: QsoRecord {
                comment: Some(comment.to_string()),
                ..Default::default()
            },
        }
    }

    #[test]
    fn compact_table_shows_comment_heading_and_content() {
        let mut terminal = Terminal::new(TestBackend::new(80, 8)).unwrap();
        let mut app = App::new("http://localhost:50051".to_string());
        app.recent_qsos.push(sample_qso("N0CALL", "Test comment"));

        terminal
            .draw(|frame| render(&app, frame, frame.area()))
            .unwrap();
        let text = screen_text(&terminal);
        assert!(text.contains("Comment"), "comment heading missing:\n{text}");
        assert!(text.contains("Test comment"), "comment missing:\n{text}");
    }

    #[test]
    fn selected_row_has_text_marker_after_filter_and_focus_changes() {
        let mut terminal = Terminal::new(TestBackend::new(80, 8)).unwrap();
        let mut app = App::new("http://localhost:50051".to_string());
        app.recent_qsos.push(sample_qso("N0ONE", "First"));
        app.recent_qsos.push(sample_qso("N0TWO", "Second"));
        app.search_text = "TWO".to_string();
        app.qso_list_focused = true;
        app.qso_selected = Some(0);

        terminal
            .draw(|frame| render(&app, frame, frame.area()))
            .unwrap();
        let text = screen_text(&terminal);
        let selected_line = text
            .lines()
            .find(|line| line.contains("N0TWO") && line.contains("2026-07-08"))
            .unwrap();
        assert!(
            selected_line.contains("> "),
            "selection marker missing:\n{text}"
        );
        assert!(!text.contains("N0ONE"), "filter did not apply:\n{text}");

        app.qso_list_focused = false;
        terminal
            .draw(|frame| render(&app, frame, frame.area()))
            .unwrap();
        let text = screen_text(&terminal);
        let row = text.lines().find(|line| line.contains("N0TWO")).unwrap();
        assert!(!row.contains("> "), "inactive row marked:\n{text}");
    }

    #[test]
    fn portable_callsign_is_visible_in_compact_table() {
        let mut terminal = Terminal::new(TestBackend::new(80, 8)).unwrap();
        let mut app = App::new("http://localhost:50051".to_string());
        app.recent_qsos.push(sample_qso("KH6/K7ABC/P", ""));
        terminal
            .draw(|frame| render(&app, frame, frame.area()))
            .unwrap();
        assert!(screen_text(&terminal).contains("KH6/K7ABC/P"));
    }

    #[test]
    fn selected_long_callsign_is_available_in_the_title() {
        let mut terminal = Terminal::new(TestBackend::new(80, 8)).unwrap();
        let mut app = App::new("http://localhost:50051".to_string());
        app.recent_qsos
            .push(sample_qso("PREFIX/K7ABC/VERY-LONG-PORTABLE", ""));
        app.qso_list_focused = true;
        app.qso_selected = Some(0);
        terminal
            .draw(|frame| render(&app, frame, frame.area()))
            .unwrap();
        let text = screen_text(&terminal);
        assert!(text.contains("PREFIX/K7ABC/VERY-LONG-PORTABLE"));
        assert!(text.contains('…'));
    }

    #[test]
    fn search_cursor_renders_at_the_edit_position() {
        let mut terminal = Terminal::new(TestBackend::new(80, 8)).unwrap();
        let mut app = App::new("http://localhost:50051".to_string());
        app.search_focused = true;
        app.search_text = "A雪B".into();
        app.search_cursor = 1;
        terminal
            .draw(|frame| render(&app, frame, frame.area()))
            .unwrap();
        assert!(screen_text(&terminal).contains("Search: A|雪"));
    }

    #[test]
    fn render_table_includes_qso_date_column() {
        let backend = TestBackend::new(120, 8);
        let mut terminal = Terminal::new(backend).unwrap();
        let mut app = App::new("http://localhost:50051".to_string());
        app.recent_qsos.push(RecentQso {
            local_id: "q1".to_string(),
            date: "2026-07-08".to_string(),
            utc: "14:32".to_string(),
            callsign: "K7ABC".to_string(),
            band: "20M".to_string(),
            mode: "SSB".to_string(),
            rst_sent: "59".to_string(),
            rst_rcvd: "59".to_string(),
            country: Some("United States".to_string()),
            grid: Some("CN87".to_string()),
            name: Some("John Smith".to_string()),
            source_record: QsoRecord::default(),
        });

        terminal
            .draw(|frame| render(&app, frame, frame.area()))
            .unwrap();
        let text = screen_text(&terminal);

        assert!(text.contains("Date"), "expected date header, got:\n{text}");
        assert!(
            text.contains("2026-07-08"),
            "expected QSO date, got:\n{text}"
        );
    }

    #[test]
    fn large_list_shows_the_selected_qso_and_previous_rows() {
        let backend = TestBackend::new(120, 8);
        let mut terminal = Terminal::new(backend).unwrap();
        let mut app = App::new("http://localhost:50051".to_string());
        for i in 0..20_000 {
            app.recent_qsos.push(RecentQso {
                local_id: i.to_string(),
                date: "2026-07-08".to_string(),
                utc: "14:32".to_string(),
                callsign: format!("K{i:05}"),
                band: "20M".to_string(),
                mode: "SSB".to_string(),
                rst_sent: "59".to_string(),
                rst_rcvd: "59".to_string(),
                country: None,
                grid: None,
                name: None,
                source_record: QsoRecord::default(),
            });
        }
        app.qso_list_focused = true;
        app.qso_selected = Some(19_999);

        terminal
            .draw(|frame| render(&app, frame, frame.area()))
            .unwrap();
        let text = screen_text(&terminal);
        assert!(text.contains("K19999"), "selected row missing:\n{text}");
        assert!(text.contains("K19998"), "previous row missing:\n{text}");
        assert!(
            !text.contains("K00000"),
            "first row was not scrolled away:\n{text}"
        );

        app.search_text = "K199".into();
        app.qso_selected = Some(99);
        terminal
            .draw(|frame| render(&app, frame, frame.area()))
            .unwrap();
        let text = screen_text(&terminal);
        assert!(
            text.contains("K19999"),
            "filtered selected row missing:\n{text}"
        );
        assert!(!text.contains("K19899"), "unmatched row visible:\n{text}");
    }

    #[test]
    fn visible_window_is_bounded_by_the_table_height() {
        assert_eq!(super::visible_start(Some(19_999), 5), 19_995);
        assert_eq!(super::visible_start(Some(2), 5), 0);
        assert_eq!(super::visible_start(None, 5), 0);
    }
}
