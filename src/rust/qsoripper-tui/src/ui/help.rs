//! Help overlay rendered as a centered popup.

use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph},
    Frame,
};

/// Render the help overlay centered over `area`.
pub(super) fn render(frame: &mut Frame, area: Rect, scroll: u16) {
    let popup = centered_rect(95, 95, area);
    frame.render_widget(Clear, popup);

    let block = Block::bordered()
        .title(" Help - Up/Down scroll, Esc closes ")
        .title_style(super::TITLE)
        .border_style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        );

    let lines = help_lines();
    let max_scroll = lines
        .len()
        .saturating_sub(usize::from(popup.height.saturating_sub(2)));
    let bounded_scroll = scroll.min(u16::try_from(max_scroll).unwrap_or(u16::MAX));
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .scroll((bounded_scroll, 0)),
        popup,
    );
}

pub(super) fn max_scroll(terminal_height: u16) -> u16 {
    let popup = centered_rect(95, 95, Rect::new(0, 0, 80, terminal_height));
    let max = help_lines()
        .len()
        .saturating_sub(usize::from(popup.height.saturating_sub(2)));
    u16::try_from(max).unwrap_or(u16::MAX)
}

fn binding(key: &'static str, desc: &'static str) -> Line<'static> {
    Line::from(vec![
        Span::raw("  "),
        Span::styled(key, super::EMPHASIS),
        Span::raw("   "),
        Span::raw(desc),
    ])
}

fn help_lines() -> Vec<Line<'static>> {
    let section = |title: &'static str| {
        Line::styled(
            title,
            Style::default().add_modifier(Modifier::UNDERLINED | Modifier::BOLD),
        )
    };
    let mut lines = vec![Line::raw("")];

    lines.push(section("  Navigation"));
    lines.push(binding("Tab / Shift+Tab  ", "Next / previous field"));
    lines.push(binding("Left / Right     ", "Cycle Band or Mode value"));
    lines.push(binding("Typing a char    ", "Type-select Band or Mode"));
    lines.push(binding("F1               ", "This help screen"));
    lines.push(binding(
        "F2               ",
        "Toggle advanced fields (F2 or Esc to close)",
    ));
    lines.push(binding(
        "Alt+1..7 / F5/F6 ",
        "Switch advanced card sections",
    ));
    lines.push(binding(
        "F10 / Alt+Enter  ",
        "Log a new QSO or update the open QSO",
    ));
    lines.push(binding(
        "F11              ",
        "Review unresolved remote uploads",
    ));
    lines.push(binding(
        "F12              ",
        "Discard a rejected draft after confirmation",
    ));
    lines.push(binding(
        "F9               ",
        "Retry an unknown save or restore a rejected draft",
    ));
    lines.push(binding("F7               ", "Reset QSO start time to now"));
    lines.push(binding(
        "F8               ",
        "Toggle rig control (read freq/mode from radio)",
    ));
    lines.push(binding("Esc              ", "Clear the current QSO"));
    lines.push(binding("Ctrl+A           ", "Select the text in the field"));
    lines.push(binding(
        "Ctrl+U           ",
        "Clear field (also Ctrl+Backspace or Ctrl+H)",
    ));
    lines.push(binding(
        "Ctrl+L           ",
        "Look up this call. Keep saved fields unchanged.",
    ));
    lines.push(binding(
        "Ctrl+P           ",
        "POTA / SOTA visits, sites and export",
    ));
    lines.push(binding("Ctrl+G           ", "Worked parks or summit"));
    lines.push(binding("Ctrl+O           ", "POTA / SOTA spots"));
    lines.push(binding("Ctrl+Q           ", "Quit"));
    lines.push(Line::raw(""));

    lines.push(section("  Alt+key: Jump to field"));
    let jumps: &[(&str, &str)] = &[
        ("Alt+C  ", "Callsign"),
        ("Alt+B  ", "Band"),
        ("Alt+M  ", "Mode"),
        ("Alt+S  ", "RST Sent"),
        ("Alt+R  ", "RST Rcvd"),
        ("Alt+O  ", "Comment"),
        ("Alt+N  ", "Notes"),
        ("Alt+F  ", "Frequency MHz"),
        ("Alt+D  ", "Date"),
        ("Alt+T  ", "Time"),
    ];
    for (key, desc) in jumps {
        lines.push(binding(key, desc));
    }
    lines.push(Line::raw(""));

    lines.push(section("  Recent QSOs panel (F3)"));
    lines.push(binding("F3               ", "Focus the QSO list"));
    lines.push(binding(
        "\u{2191} / \u{2193}            ",
        "Navigate QSO entries",
    ));
    lines.push(binding("Enter            ", "Load selected QSO into form"));
    lines.push(binding("D / Delete       ", "Move selected QSO to trash"));
    lines.push(binding(
        "Ctrl+T           ",
        "Open trash. R restores a QSO after confirmation.",
    ));
    lines.push(binding(
        "P in Trash       ",
        "Review a purge. Y confirms. Esc cancels.",
    ));
    lines.push(binding("Esc / F3         ", "Return focus to form"));
    lines.push(Line::raw(""));

    lines.push(Line::from(Span::styled(
        "       Up/Down scroll, Esc or F1 closes",
        Style::default().add_modifier(Modifier::ITALIC),
    )));

    lines
}

/// Compute a centered [`Rect`] that is `percent_x`% wide and `percent_y`% tall within `r`.
fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let margin_v = (100 - percent_y) / 2;
    let margin_h = (100 - percent_x) / 2;

    let vertical = Layout::vertical([
        Constraint::Percentage(margin_v),
        Constraint::Percentage(percent_y),
        Constraint::Percentage(margin_v),
    ])
    .split(r);

    let middle = vertical.get(1).copied().unwrap_or(r);

    let horizontal = Layout::horizontal([
        Constraint::Percentage(margin_h),
        Constraint::Percentage(percent_x),
        Constraint::Percentage(margin_h),
    ])
    .split(middle);

    horizontal.get(1).copied().unwrap_or(middle)
}
