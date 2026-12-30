use qsoripper_core::{
    proto::qsoripper::domain::{Spot, SpotFeedStatus, SpotSource},
    utc,
};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    text::Line,
    widgets::{Block, Paragraph},
    Frame,
};
use time::OffsetDateTime;

use super::{format_frequency_mhz, Spots};
use crate::ui::{EMPHASIS, SELECTION};

fn program(source: SpotSource) -> &'static str {
    match source {
        SpotSource::Pota => "POTA",
        SpotSource::Sota => "SOTA",
        _ => "?",
    }
}

fn feed(status: SpotFeedStatus) -> &'static str {
    match status {
        SpotFeedStatus::Connected => "connected",
        SpotFeedStatus::Connecting => "connecting",
        SpotFeedStatus::Disabled => "disabled",
        SpotFeedStatus::Disconnected => "offline",
        SpotFeedStatus::Error => "error",
        SpotFeedStatus::Unspecified => "unknown",
    }
}

fn mode(row: &Spot) -> String {
    if row.mode.is_empty() {
        "Unknown".into()
    } else if row.mode_inferred {
        format!("{}?", row.mode)
    } else {
        row.mode.clone()
    }
}

fn direction(row: &Spot) -> String {
    match (row.distance_km, row.bearing_deg) {
        (Some(km), Some(deg)) => format!("{km:.0} km  {deg:03.0} deg"),
        (Some(km), None) => format!("{km:.0} km"),
        _ => String::new(),
    }
}

#[cfg(test)]
#[test]
fn same_site_displays_zero_distance_without_a_bearing() {
    let spot = Spot {
        distance_km: Some(0.0),
        ..Spot::default()
    };
    assert_eq!(direction(&spot), "0 km");
}

impl Spots {
    pub(in crate::portable) fn render(&self, frame: &mut Frame, area: Rect) {
        let block = Block::bordered()
            .title(" POTA / SOTA spots ")
            .title_top(Line::from(" Esc return ").right_aligned())
            .title_bottom(" Arrows select   F5 refresh   F6 tune radio   Enter prepare QSO ")
            .title_style(EMPHASIS);
        let inside = block.inner(area);
        frame.render_widget(block, area);
        let [health, header, list, detail] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(2),
            Constraint::Length(8),
        ])
        .areas(inside);
        let status = self
            .snapshot
            .feeds
            .iter()
            .filter(|f| matches!(f.source(), SpotSource::Pota | SpotSource::Sota))
            .map(|f| format!("{} {}", program(f.source()), feed(f.status())))
            .collect::<Vec<_>>()
            .join("    ");
        frame.render_widget(
            Line::raw(format!("  {status}    {} spots", self.snapshot.spots.len())),
            health,
        );
        let mut heading =
            "  UTC   Feed Callsign      MHz         Mode    Site                  State".to_owned();
        let wide = list.width >= 98;
        if wide {
            heading.push_str("   From station");
        }
        frame.render_widget(Line::styled(heading, EMPHASIS), header);
        let skip = self
            .index
            .map_or(0, |i| (i + 1).saturating_sub(list.height.into()));
        let rows = self
            .snapshot
            .spots
            .iter()
            .enumerate()
            .skip(skip)
            .take(list.height.into())
            .map(|(i, row)| {
                let time = row
                    .spotted_at
                    .as_ref()
                    .and_then(|stamp| OffsetDateTime::from_unix_timestamp(stamp.seconds).ok())
                    .map_or_else(|| "  ?  ".into(), utc::format_minutes);
                let stale = if self.stale(row) { "Stale" } else { "" };
                let selected = self.index == Some(i);
                let text = format!(
                    "{} {time} {:4} {:13.13} {:11} {:7.7} {:21.21} {stale:5}   {}",
                    if selected { ">" } else { " " },
                    program(row.source()),
                    row.callsign,
                    format_frequency_mhz(row.frequency_hz),
                    mode(row),
                    row.references.join(","),
                    if wide { direction(row) } else { String::new() }
                );
                if selected {
                    Line::styled(text, SELECTION)
                } else {
                    Line::raw(text)
                }
            })
            .collect::<Vec<_>>();
        frame.render_widget(Paragraph::new(rows), list);
        self.render_detail(frame, detail);
    }

    fn render_detail(&self, frame: &mut Frame, area: Rect) {
        let mut lines = vec![Line::styled(&*self.notice, EMPHASIS)];
        if let Some(spot) = self.selected() {
            let tune = if self.can_tune() {
                self.current().map_or_else(String::new, |context| {
                    if context.radio_mode.is_empty() {
                        "Tune frequency only.".into()
                    } else {
                        format!("Tune with {}.", context.radio_mode)
                    }
                })
            } else {
                "Tune unavailable.".into()
            };
            let pair = self.companion().map_or_else(String::new, |other| {
                format!(
                    "[{}] Space also include {}  {}",
                    if self.include { "x" } else { " " },
                    program(other.source()),
                    other.references.join(",")
                )
            });
            lines.push(Line::styled(
                format!(
                    "{}  {}  {}",
                    spot.callsign,
                    spot.references.join(","),
                    direction(spot)
                ),
                EMPHASIS,
            ));
            lines.push(Line::raw(format!("{}  {}", spot.site_name, spot.comment)));
            lines.push(Line::raw(if self.checking.is_none() {
                self.review(spot)
            } else {
                String::new()
            }));
            lines.push(Line::raw(pair));
            lines.push(Line::raw(format!(
                "{tune}  Prepare fills the form. F10 logs from the form."
            )));
        }
        frame.render_widget(Paragraph::new(lines).block(Block::bordered()), area);
    }
}
