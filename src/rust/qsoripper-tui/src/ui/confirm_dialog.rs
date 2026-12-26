//! Centered confirmation popup for destructive actions.

use ratatui::{
    layout::{Alignment, Constraint, Flex, Layout, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph},
    Frame,
};

use crate::app::App;

/// Keep the target visible until the engine confirms the deletion.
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
        .title_style(super::TITLE)
        .border_style(Style::default().fg(Color::Red));

    let mut lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::raw("  Delete "),
            Span::styled(subject.as_str(), super::EMPHASIS),
            Span::raw("?"),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled("  [ Y / Enter: Delete ]", super::EMPHASIS),
            Span::raw("   "),
            Span::raw("[ N / Esc: Cancel ]"),
        ]),
        Line::from(""),
    ];

    if app.delete_inflight {
        lines = vec![
            Line::raw(""),
            Line::raw(format!("  Moving {subject} to trash...")),
        ];
    }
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

    fn render_dialog() -> String {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let app = App::new("http://127.0.0.1:1".to_string());
        terminal.draw(|frame| render(&app, frame)).unwrap();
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
        let output = render_dialog();
        assert!(output.contains("Y / Enter: Delete"));
        assert!(output.contains("N / Esc: Cancel"));
    }
}
