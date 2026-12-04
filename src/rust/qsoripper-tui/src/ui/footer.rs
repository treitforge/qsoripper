//! Footer bar showing key binding hints.

use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
    Frame,
};

/// Render the key-binding hint footer into `area`.
pub(super) fn render(frame: &mut Frame, area: Rect) {
    let full_hints: &[(&str, &str)] = &[
        ("Tab", "Next field"),
        ("\u{2190}/\u{2192}", "Cycle Band/Mode"),
        ("F1", "Help"),
        ("F2", "Advanced"),
        ("F3", "QSO List"),
        ("F4", "Search"),
        ("F5/F6", "Adv tabs"),
        ("F8", "Rig ctrl"),
        ("F10", "Log QSO (Alt+Enter)"),
        ("F11", "Uploads"),
        ("Esc", "Clear QSO"),
        ("Ctrl+Bksp", "Clear field"),
        ("Ctrl+Q", "Quit"),
    ];

    let compact_hints: &[(&str, &str)] = &[
        ("Tab", "Next"),
        ("F1", "Help"),
        ("F2", "Card"),
        ("F3", "List"),
        ("F4", "Find"),
        ("F10", "Log"),
        ("Esc", "Clear"),
        ("Ctrl+Q", "Quit"),
    ];
    let hints = if area.width < 186 {
        compact_hints
    } else {
        full_hints
    };

    let mut spans: Vec<Span> = Vec::new();
    for (i, (key, desc)) in hints.iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw("  "));
        }
        spans.push(Span::styled(
            *key,
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(" "));
        spans.push(Span::styled(*desc, Style::default().fg(Color::DarkGray)));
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
                .draw(|frame| super::render(frame, Rect::new(0, 0, width, 1)))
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
