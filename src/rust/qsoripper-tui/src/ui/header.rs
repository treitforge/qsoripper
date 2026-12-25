//! Header bar: application title, space weather summary, and live UTC clock.

use ratatui::{
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
    Frame,
};

use crate::app::{App, EngineStatus};

/// Render the header bar into `area`.
pub(super) fn render(app: &App, frame: &mut Frame, area: Rect) {
    let compact = area.width < 130;
    // Keep 13 columns for the engine warning when expanding the rig readout.
    let compact_rig = area.width < 92;
    let cols = Layout::horizontal(if compact {
        [
            Constraint::Length(13),
            Constraint::Fill(1),
            Constraint::Length(if compact_rig { 16 } else { 28 }),
            Constraint::Length(14),
            Constraint::Length(24),
        ]
    } else {
        [
            Constraint::Length(13),
            Constraint::Fill(1),
            Constraint::Length(28),
            Constraint::Length(30),
            Constraint::Length(26),
        ]
    })
    .split(area);

    let title_area = cols.first().copied().unwrap_or(area);
    let engine_area = cols.get(1).copied().unwrap_or(area);
    let rig_area = cols.get(2).copied().unwrap_or(area);
    let sw_area = cols.get(3).copied().unwrap_or(area);
    let clock_area = cols.get(4).copied().unwrap_or(area);

    // Title.
    let title_block = Block::default()
        .borders(Borders::TOP | Borders::LEFT | Borders::BOTTOM)
        .border_style(Style::default().fg(Color::Cyan));
    let title_text = Line::from(vec![Span::styled(
        " QsoRipper ",
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    )]);
    frame.render_widget(
        Paragraph::new(title_text)
            .block(title_block)
            .alignment(Alignment::Left),
        title_area,
    );

    // Engine reachability — sits next to the rig status so a downed server is
    // impossible to miss.
    let engine_block = Block::default()
        .borders(Borders::TOP | Borders::BOTTOM)
        .border_style(Style::default().fg(Color::Cyan));
    let engine_line = Line::from(
        if compact && matches!(app.engine_status, EngineStatus::Unreachable { .. }) {
            vec![Span::styled(
                "✖ engine down",
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            )]
        } else {
            engine_status_spans(app)
        },
    );
    frame.render_widget(
        Paragraph::new(engine_line)
            .block(engine_block)
            .alignment(Alignment::Left),
        engine_area,
    );

    // Rig control
    let rig_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));
    frame.render_widget(
        Paragraph::new(rig_status_line(app, compact_rig))
            .block(rig_block)
            .alignment(Alignment::Left),
        rig_area,
    );

    // Space weather
    let sw_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));
    let sw_line = if compact {
        compact_space_weather_line(app)
    } else {
        space_weather_line(app)
    };
    frame.render_widget(
        Paragraph::new(sw_line)
            .block(sw_block)
            .alignment(Alignment::Left),
        sw_area,
    );

    // UTC clock
    let clock_block = Block::default()
        .borders(Borders::TOP | Borders::RIGHT | Borders::BOTTOM)
        .border_style(Style::default().fg(Color::Cyan));
    let utc_text = Line::from(vec![
        Span::styled("UTC ", Style::default().fg(Color::DarkGray)),
        Span::styled(
            format!("{} ", app.utc_now),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(utc_text)
            .block(clock_block)
            .alignment(Alignment::Right),
        clock_area,
    );
}

fn compact_space_weather_line(app: &App) -> Line<'static> {
    let Some(sw) = &app.space_weather else {
        return Line::from(Span::styled(" W: --", Style::default().fg(Color::DarkGray)));
    };
    let k = sw
        .k_index
        .map_or_else(|| "?".to_string(), |value| format!("{value:.0}"));
    let sfi = sw
        .solar_flux
        .map_or_else(|| "?".to_string(), |value| format!("{value:.0}"));
    let k_color = sw.k_index.map_or(Color::DarkGray, |value| {
        if value <= 3.0 {
            Color::Green
        } else if value <= 5.0 {
            Color::Yellow
        } else {
            Color::Red
        }
    });
    Line::from(vec![
        Span::raw(" "),
        Span::styled(format!("K={k}"), Style::default().fg(k_color)),
        Span::raw(" "),
        Span::styled(format!("SFI={sfi}"), Style::default().fg(Color::Cyan)),
    ])
}

/// Build the space weather summary line for the header.
fn space_weather_line(app: &App) -> Line<'static> {
    let Some(sw) = &app.space_weather else {
        return Line::from(Span::styled(
            " Space weather unavailable",
            Style::default().fg(Color::DarkGray),
        ));
    };

    let k_str = sw
        .k_index
        .map_or_else(|| "K=?".to_string(), |k| format!("K={k:.0}"));
    let solar_str = sw
        .solar_flux
        .map_or_else(|| "SFI=?".to_string(), |sf| format!("SFI={sf:.0}"));
    let spots_str = sw
        .sunspot_number
        .map_or_else(|| "SN=?".to_string(), |sn| format!("SN={sn}"));

    let k_color = sw.k_index.map_or(Color::DarkGray, |k| {
        if k <= 3.0 {
            Color::Green
        } else if k <= 5.0 {
            Color::Yellow
        } else {
            Color::Red
        }
    });

    Line::from(vec![
        Span::raw(" "),
        Span::styled(
            k_str,
            Style::default().fg(k_color).add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(solar_str, Style::default().fg(Color::Cyan)),
        Span::raw("  "),
        Span::styled(spots_str, Style::default().fg(Color::Yellow)),
    ])
}

/// Build the rig control status line for the header.
fn rig_status_line(app: &App, compact: bool) -> Line<'_> {
    use crate::app::RigStatus;

    if !app.rig_control_enabled {
        return Line::from(Span::styled(
            " Rig: OFF",
            Style::default().fg(Color::DarkGray),
        ));
    }

    let Some(ref rig) = app.rig_info else {
        return Line::from(Span::styled(
            " Rig: waiting…",
            Style::default().fg(Color::DarkGray),
        ));
    };

    let (status_label, status_color) = match rig.status {
        RigStatus::Connected => ("●", Color::Green),
        RigStatus::Disconnected => ("○", Color::Yellow),
        RigStatus::Error => ("✖", Color::Red),
        RigStatus::Disabled => ("–", Color::DarkGray),
    };

    let indicator = Span::styled(
        status_label,
        Style::default()
            .fg(status_color)
            .add_modifier(Modifier::BOLD),
    );
    let padding = if compact { "" } else { " " };
    if rig.status != RigStatus::Connected {
        let label = match rig.status {
            RigStatus::Disconnected => "disconnected",
            RigStatus::Error if compact => "Rig error",
            RigStatus::Error => rig.error_message.as_deref().unwrap_or("error"),
            RigStatus::Disabled => "disabled",
            RigStatus::Connected => unreachable!(),
        };
        return Line::from(vec![
            Span::raw(padding),
            indicator,
            Span::raw(" "),
            Span::styled(label, Style::default().fg(status_color)),
        ]);
    }

    let freq = rig.frequency_display.as_str();
    let frequency_style = Style::default()
        .fg(Color::White)
        .add_modifier(Modifier::BOLD);
    if compact {
        let value = freq.trim_end_matches(" MHz");
        if value.len() > 12 {
            return Line::styled(value, frequency_style);
        }
        return Line::from(vec![
            indicator,
            Span::raw(" "),
            Span::styled(value, frequency_style),
        ]);
    }
    let mode = rig
        .mode
        .as_deref()
        .or(rig.submode.as_deref())
        .unwrap_or("?");

    Line::from(vec![
        Span::raw(" "),
        indicator,
        Span::raw(" "),
        Span::styled(freq, frequency_style),
        Span::raw(" "),
        Span::styled(mode, Style::default().fg(Color::Cyan)),
    ])
}

/// Build the engine reachability spans rendered next to the title.
///
/// Returns spans (rather than a full `Line`) so the caller can append them to
/// the existing title content without owning a separate header column.
fn engine_status_spans(app: &App) -> Vec<Span<'static>> {
    match &app.engine_status {
        EngineStatus::Connected => vec![
            Span::styled(
                "●",
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled("engine", Style::default().fg(Color::Green)),
        ],
        EngineStatus::Unreachable { .. } => vec![
            Span::styled(
                "✖",
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(
                format!("engine unreachable @ {}", app.endpoint),
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            ),
        ],
        EngineStatus::Unknown => vec![
            Span::styled("○", Style::default().fg(Color::DarkGray)),
            Span::raw(" "),
            Span::styled("engine ...", Style::default().fg(Color::DarkGray)),
        ],
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use ratatui::{backend::TestBackend, layout::Rect, style::Color, Terminal};

    use super::{engine_status_spans, render};
    use crate::app::{App, EngineStatus, RigInfo, RigStatus};

    fn make_app() -> App {
        App::new("http://127.0.0.1:50051".to_string())
    }

    fn header_text_width(app: &App, width: u16) -> String {
        let backend = TestBackend::new(width, 3);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| render(app, f, Rect::new(0, 0, width, 3)))
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        let mut out = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                out.push_str(buffer[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    fn header_text(app: &App) -> String {
        header_text_width(app, 160)
    }

    #[test]
    fn compact_rig_readout_keeps_all_digits_and_complete_status_labels() {
        let mut app = make_app();
        app.rig_info = Some(RigInfo {
            frequency_display: "7.030.321 MHz".into(),
            frequency_hz: 7_030_321,
            mode: Some("CW".into()),
            submode: None,
            band: Some("40M".into()),
            frequency_rx_hz: None,
            band_rx: None,
            tx_power_watts: None,
            status: RigStatus::Connected,
            error_message: None,
        });
        let small = header_text_width(&app, 80);
        assert!(small.contains("7.030.321"));
        assert!(!small.contains("7.030.321 M"));
        assert!(header_text_width(&app, 100).contains("7.030.321 MHz CW"));

        let rig = app.rig_info.as_mut().unwrap();
        rig.frequency_display = "1296.123.456 MHz".into();
        rig.frequency_hz = 1_296_123_456;
        assert!(header_text_width(&app, 80).contains("1296.123.456"));
        let rig = app.rig_info.as_mut().unwrap();
        rig.frequency_display = "10368.123.456 MHz".into();
        rig.frequency_hz = 10_368_123_456;
        assert!(header_text_width(&app, 80).contains("10368.123.456"));
        app.rig_info.as_mut().unwrap().status = RigStatus::Disconnected;
        assert!(header_text_width(&app, 80).contains("disconnected"));
        let rig = app.rig_info.as_mut().unwrap();
        rig.status = RigStatus::Error;
        rig.error_message = Some("Rig control service unavailable".into());
        assert!(header_text_width(&app, 80).contains("Rig error"));
    }

    #[test]
    fn compact_header_keeps_important_status_visible() {
        for width in [80, 91, 92, 100] {
            let mut app = make_app();
            app.engine_status = EngineStatus::Connected;
            let text = header_text_width(&app, width);
            assert!(text.contains("QsoRipper"), "width {width}:\n{text}");
            assert!(text.contains("engine"), "width {width}:\n{text}");
            assert!(text.contains("Rig:"), "width {width}:\n{text}");
            assert!(text.contains("UTC"), "width {width}:\n{text}");

            app.engine_status = EngineStatus::Unreachable {
                message: "offline".into(),
            };
            let text = header_text_width(&app, width);
            assert!(text.contains("engine down"), "width {width}:\n{text}");
        }
    }

    #[test]
    fn engine_unreachable_renders_red_message_with_endpoint() {
        let mut app = make_app();
        app.engine_status = EngineStatus::Unreachable {
            message: "transport error".to_string(),
        };
        let text = header_text(&app);
        assert!(
            text.contains("engine unreachable @ http://127.0.0.1:50051"),
            "expected unreachable banner with endpoint, got:\n{text}"
        );
        assert!(text.contains('✖'), "expected red ✖ glyph, got:\n{text}");

        let spans = engine_status_spans(&app);
        assert!(spans.iter().any(|s| s.style.fg == Some(Color::Red)));
    }

    #[test]
    fn engine_connected_renders_green_indicator() {
        let mut app = make_app();
        app.engine_status = EngineStatus::Connected;
        let text = header_text(&app);
        assert!(text.contains('●'), "expected green ● glyph, got:\n{text}");
        assert!(
            text.contains("engine"),
            "expected 'engine' label, got:\n{text}"
        );

        let spans = engine_status_spans(&app);
        assert!(spans.iter().any(|s| s.style.fg == Some(Color::Green)));
    }

    #[test]
    fn engine_unknown_renders_dim_indicator() {
        let app = make_app();
        let text = header_text(&app);
        assert!(text.contains('○'), "expected dim ○ glyph, got:\n{text}");
        assert!(
            text.contains("engine ..."),
            "expected 'engine ...' placeholder, got:\n{text}"
        );

        let spans = engine_status_spans(&app);
        assert!(spans.iter().any(|s| s.style.fg == Some(Color::DarkGray)));
    }
}
