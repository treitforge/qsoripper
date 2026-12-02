//! Centered confirmation popup for destructive actions.

use ratatui::{
    layout::{Alignment, Constraint, Flex, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph},
    Frame,
};

use crate::app::App;

/// Render a "are you sure?" popup over whatever is already drawn.
pub(super) fn render(app: &App, frame: &mut Frame) {
    let subject = app
        .delete_candidate_id
        .as_deref()
        .and_then(|id| app.find_qso_by_id(id))
        .map_or_else(
            || "this QSO".to_string(),
            |q| format!("{} on {} {}", q.callsign, q.band, q.mode),
        );

    let popup_area = centered_rect(50, 8, frame.area());

    let block = Block::bordered()
        .title(" Delete QSO ")
        .title_style(Style::default().fg(Color::Red).add_modifier(Modifier::BOLD))
        .border_style(Style::default().fg(Color::Red));

    let lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::raw("  Delete "),
            Span::styled(
                subject,
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("?"),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "  [ Y / Enter: Delete ]",
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            ),
            Span::raw("   "),
            Span::styled("[ N / Esc: Cancel ]", Style::default().fg(Color::Green)),
        ]),
        Line::from(""),
    ];

    let paragraph = Paragraph::new(lines)
        .block(block)
        .alignment(Alignment::Left);

    frame.render_widget(Clear, popup_area);
    frame.render_widget(paragraph, popup_area);
}

/// Render a purge confirmation popup over whatever is already drawn.
pub(super) fn render_purge(frame: &mut Frame) {
    let popup_area = centered_rect(50, 9, frame.area());

    let block = Block::bordered()
        .title(" Purge Deleted QSOs ")
        .title_style(Style::default().fg(Color::Red).add_modifier(Modifier::BOLD))
        .border_style(Style::default().fg(Color::Red));

    let lines = vec![
        Line::from(""),
        Line::from(Span::styled(
            "  Permanently delete ALL trashed QSOs?",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            "  This cannot be undone.",
            Style::default().fg(Color::Red),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "  [ Y / Enter: Confirm ]",
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            ),
            Span::raw("   "),
            Span::styled("[ N / Esc: Cancel ]", Style::default().fg(Color::Green)),
        ]),
        Line::from(""),
    ];

    let paragraph = Paragraph::new(lines)
        .block(block)
        .alignment(Alignment::Left);

    frame.render_widget(Clear, popup_area);
    frame.render_widget(paragraph, popup_area);
}

/// Center the popup while retaining enough width for both actions.
fn centered_rect(percent_x: u16, height: u16, area: Rect) -> Rect {
    let vertical = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(height),
        Constraint::Fill(1),
    ])
    .flex(Flex::Center)
    .split(area);

    let mid = vertical.get(1).copied().unwrap_or(area);

    let width = (mid.width.saturating_mul(percent_x) / 100)
        .max(50)
        .min(mid.width);
    let horizontal = Layout::horizontal([Constraint::Length(width)])
        .flex(Flex::Center)
        .split(mid);

    horizontal.first().copied().unwrap_or(mid)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use ratatui::{backend::TestBackend, Terminal};

    use super::*;

    fn render_dialog(purge: bool) -> String {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let app = App::new("http://127.0.0.1:1".to_string());
        terminal
            .draw(|frame| {
                if purge {
                    render_purge(frame);
                } else {
                    render(&app, frame);
                }
            })
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect()
    }

    #[test]
    fn minimum_terminal_shows_delete_and_cancel_actions() {
        let output = render_dialog(false);
        assert!(output.contains("Y / Enter: Delete"));
        assert!(output.contains("N / Esc: Cancel"));
    }

    #[test]
    fn minimum_terminal_shows_purge_and_cancel_actions() {
        let output = render_dialog(true);
        assert!(output.contains("Y / Enter: Confirm"));
        assert!(output.contains("N / Esc: Cancel"));
    }
}
