//! Footer bar showing key binding hints.

use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::Paragraph,
    Frame,
};

use crate::app::{App, View};

/// Only advertise keys that act on the visible selection or form.
pub(super) fn render(app: &App, frame: &mut Frame, area: Rect) {
    let save = if app.editing_local_id.is_some() {
        "Update QSO"
    } else {
        "Log QSO"
    };
    let hints: &[(&str, &str)] = if app.search_focused {
        &[
            ("F1", "Help"),
            ("Home/End", "Move"),
            ("Enter", "List"),
            ("Tab", "Form"),
            ("Esc", "Clear"),
            ("Ctrl+Q", "Quit"),
        ]
    } else if app.qso_list_focused {
        &[
            ("F1", "Help"),
            ("Enter", "Load"),
            ("F2", "Card"),
            ("F4", "Find"),
            ("D", "Delete"),
            ("Esc", "Form"),
            ("Ctrl+Q", "Quit"),
        ]
    } else if matches!(app.view, View::Advanced) {
        &[
            ("F1", "Help"),
            ("F5/F6", "Tabs"),
            ("Tab", "Field"),
            ("F10", save),
            ("Esc", "Return"),
            ("Ctrl+Q", "Quit"),
        ]
    } else {
        &[
            ("F1", "Help"),
            ("F2", "Card"),
            ("F3", "List"),
            ("F4", "Find"),
            ("F8", "Rig"),
            ("F10", save),
            ("Ctrl+Q", "Quit"),
        ]
    };

    render_hints(frame, area, hints);
}

pub(super) fn render_hints(frame: &mut Frame, area: Rect, hints: &[(&str, &str)]) {
    let mut spans = Vec::with_capacity(hints.len() * 4);
    for (i, &(key, desc)) in hints.iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw("  "));
        }
        spans.push(Span::styled(
            key,
            Style::default().fg(Color::Black).bg(Color::Cyan),
        ));
        spans.push(Span::raw(" "));
        spans.push(Span::raw(desc));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use ratatui::{backend::TestBackend, layout::Rect, Terminal};

    #[test]
    fn compact_footer_keeps_quit_and_log_hints_visible() {
        for width in [80, 100] {
            let backend = TestBackend::new(width, 1);
            let mut terminal = Terminal::new(backend).unwrap();
            terminal
                .draw(|frame| {
                    super::render(
                        &crate::app::App::new(String::new()),
                        frame,
                        Rect::new(0, 0, width, 1),
                    );
                })
                .unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect();
            assert!(text.contains("F10"), "width {width}: {text}");
            assert!(text.contains("Ctrl+Q"), "width {width}: {text}");
        }
    }
}
