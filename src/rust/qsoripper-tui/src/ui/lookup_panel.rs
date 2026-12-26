//! Callsign lookup result panel.

use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph},
    Frame,
};

use crate::app::App;

/// Render the lookup result panel into `area`.
pub(super) fn render(app: &App, frame: &mut Frame, area: Rect) {
    let hint = if app.lookup_pending {
        format!("Looking up {}...", app.form.callsign)
    } else if app.form.callsign.trim().len() < 3 || app.qso_list_focused || app.search_focused {
        String::new()
    } else if app.editing_local_id.is_some() {
        "Ctrl+L Lookup   Results do not change this QSO.".into()
    } else {
        "Ctrl+L Lookup".into()
    };
    if area.height == 1 {
        let summary = app.lookup_result.as_ref().map_or_else(
            || format!(" {hint}"),
            |info| {
                format!(
                    " Lookup: {}  {}  {}  {}  {}",
                    info.callsign,
                    info.name.as_deref().unwrap_or(""),
                    info.qth.as_deref().unwrap_or(""),
                    info.grid.as_deref().unwrap_or(""),
                    info.country.as_deref().unwrap_or("")
                )
            },
        );
        frame.render_widget(Paragraph::new(summary), area);
        return;
    }
    let title = if let Some(info) = &app.lookup_result {
        format!(" Lookup: {} ", info.callsign)
    } else {
        " Lookup ".to_string()
    };

    let block = Block::bordered()
        .title(title)
        .title_style(super::TITLE)
        .border_style(Style::default().fg(Color::Cyan));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let Some(info) = &app.lookup_result else {
        frame.render_widget(Paragraph::new(hint), inner);
        return;
    };

    let halves =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).split(inner);

    let left_area = halves.first().copied().unwrap_or(inner);
    let right_area = halves.get(1).copied().unwrap_or(inner);

    // Left column: name, QTH
    let name_line = Line::from(vec![
        Span::raw("Name  "),
        Span::styled(info.name.as_deref().unwrap_or("—"), super::EMPHASIS),
    ]);
    let qth_line = Line::from(vec![
        Span::raw("QTH   "),
        Span::raw(info.qth.as_deref().unwrap_or("—")),
    ]);
    frame.render_widget(Paragraph::new(vec![name_line, qth_line]), left_area);

    // Right column: grid, CQ zone, country
    let grid_line = Line::from(vec![
        Span::raw("Grid    "),
        Span::raw(info.grid.as_deref().unwrap_or("—")),
    ]);
    let zone_line = Line::from(vec![
        Span::raw("CQ Zone "),
        Span::raw(
            info.cq_zone
                .map_or_else(|| "—".to_string(), |z| z.to_string()),
        ),
        Span::raw("  "),
        Span::raw("Country "),
        Span::raw(info.country.as_deref().unwrap_or("—")),
    ]);
    frame.render_widget(Paragraph::new(vec![grid_line, zone_line]), right_area);
}
