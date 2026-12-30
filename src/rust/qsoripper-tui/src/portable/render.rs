use qsoripper_core::{
    geodesy::{distance_km, initial_bearing_deg},
    proto::qsoripper::domain::{ActivationSession, ActivationStatus, ActivityProgram},
};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Paragraph},
    Frame,
};
use time::OffsetDateTime;

use crate::{
    app::App,
    form::Field,
    ui::{log_form::field_value, EMPHASIS, SELECTION},
};

use super::{
    panel::{Focus, Panel},
    Portable,
};

pub(super) fn heading(session: &ActivationSession, compact: bool) -> String {
    let status = if session.status() == ActivationStatus::Active {
        "Active"
    } else {
        "Stopped"
    };
    let program =
        if session.references.len() > 1 && session.references.iter().any(|r| r.contains('/')) {
            "POTA+SOTA"
        } else if session.program() == ActivityProgram::Sota {
            "SOTA"
        } else {
            "POTA"
        };
    let refs = if compact && session.references.len() > 2 {
        format!(
            "{} +{}",
            session.references.first().map_or("", String::as_str),
            session.references.len() - 1
        )
    } else {
        session.references.join(",")
    };
    format!("{status} {program} {refs}")
}

fn summary(session: &ActivationSession, count: Option<u64>) -> String {
    let end = session
        .ended_at
        .as_ref()
        .map_or_else(|| OffsetDateTime::now_utc().unix_timestamp(), |t| t.seconds);
    let seconds = session
        .started_at
        .as_ref()
        .map_or(0, |t| end.saturating_sub(t.seconds).max(0));
    let unit = if count == Some(1) { "QSO" } else { "QSOs" };
    let count = count.map_or_else(|| "?".into(), |n| n.to_string());
    format!(
        "{}  {:02}:{:02}  {count} {unit}",
        heading(session, true),
        seconds / 3600,
        seconds / 60 % 60
    )
}

fn location(session: &ActivationSession) -> String {
    session
        .station_snapshot
        .as_ref()
        .and_then(|s| s.activity_location.as_ref())
        .map_or_else(
            || "Reference only. Location unknown.".into(),
            |s| format!("{}  {}  {}", s.display_name, s.grid, s.region),
        )
}

impl Portable {
    pub(crate) fn label(&self) -> String {
        self.state.session.as_ref().map_or_else(
            || {
                if self.error.is_some() {
                    " Ctrl+P POTA/SOTA unknown "
                } else {
                    " Ctrl+P POTA/SOTA  Ctrl+O spots "
                }
                .into()
            },
            |visit| format!(" Ctrl+P {} ", summary(visit, self.state.qso_count)),
        )
    }

    pub(crate) fn site_hint(&self, app: &App) -> String {
        if let Some(review) = app.form.review_text() {
            if !matches!(app.form.focused, Field::WorkedSites | Field::LocalSites) {
                return format!(" {review} ");
            }
        }
        let local = app.form.focused == Field::LocalSites;
        let text = if local {
            &app.form.local_sites
        } else {
            &app.form.worked_sites
        };
        if !text.is_empty() && text == &self.hint.text {
            if let Some(site) = &self.hint.site {
                let mut label =
                    format!(" {}  {}  {} ", site.reference, site.display_name, site.grid);
                let origin = self
                    .state
                    .session
                    .as_ref()
                    .and_then(|s| s.station_snapshot.as_ref())
                    .and_then(|s| s.activity_location.as_ref())
                    .and_then(|s| s.coordinates.as_ref());
                if !local && app.editing_local_id.is_none() {
                    if let (Some(a), Some(b)) = (origin, site.coordinates.as_ref()) {
                        use std::fmt::Write;
                        let _ = write!(label, " {:.0} km", distance_km(a, b));
                        if let Some(bearing) = initial_bearing_deg(a, b) {
                            let _ = write!(label, "  {bearing:.0} deg ");
                        }
                    }
                }
                return label;
            }
            if !self.hint.message.is_empty() {
                return format!(" {} ", self.hint.message);
            }
        }
        if !app.form.local_sites.is_empty() {
            return format!(" My sites: {} ", app.form.local_sites);
        }
        self.state
            .session
            .as_ref()
            .map_or_else(String::new, |s| format!(" {} ", location(s)))
    }

    pub(crate) fn render(&self, app: &App, frame: &mut Frame, area: Rect) {
        if let Some(spots) = &self.spots {
            spots.render(frame, area);
            return;
        }
        let Some(panel) = &self.panel else { return };
        let program = if panel.summit { "SOTA" } else { "POTA" };
        let block = Block::bordered()
            .title(format!(" POTA / SOTA visits   F2 program: {program} "))
            .title_top(Line::from(" Esc return ").right_aligned())
            .title_style(EMPHASIS);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let [form, lists, detail, hints] = Layout::vertical([
            Constraint::Length(6),
            Constraint::Fill(1),
            Constraint::Length(5),
            Constraint::Length(4),
        ])
        .areas(inner);
        let (header, subtitle) = self.state.session.as_ref().map_or_else(
            || {
                (
                    self.error.unwrap_or("No active visit").into(),
                    "Enter local references with the operating site first.".into(),
                )
            },
            |s| {
                (
                    summary(s, self.state.qso_count),
                    format!("F7 Stop before starting another.  {}", location(s)),
                )
            },
        );
        let inputs = vec![
            Line::styled(header, EMPHASIS),
            Line::raw(subtitle),
            panel.line(Focus::Local, "Ctrl+L Local", &panel.refs, form.width),
            panel.line(Focus::Notes, "Notes", &panel.notes, form.width),
            panel.line(Focus::Query, "Ctrl+F Find", &panel.query, form.width),
            Line::raw(format!("Catalog  {}", panel.status)),
        ];
        frame.render_widget(Paragraph::new(inputs), form);
        let [sites, visits] =
            Layout::horizontal([Constraint::Percentage(42), Constraint::Fill(1)]).areas(lists);
        panel.render_sites(frame, sites);
        panel.render_visits(frame, visits);
        panel.render_detail(app, frame, detail);
        let last = if app.editing_local_id.is_some() {
            "F9 Assign   F10 Detach   Y Confirm   N Cancel   Esc Return"
        } else {
            "Ctrl+G Use worked site   Enter Add local site   Tab Next   Esc Return"
        };
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(
                    "F2 Program  F3 Visits  F4 Update catalog  F5 Refresh visits  Ctrl+E Export",
                ),
                Line::from(
                    "F6 Start    F7 Stop    F8 Resume    Up/Down Select    PgUp/PgDn More visits",
                ),
                Line::from(
                    "Ctrl+F Find by name or reference   Enter Search   Ctrl+L Local references",
                ),
                Line::from(last),
            ]),
            hints,
        );
    }
}

impl Panel {
    fn line(&self, focus: Focus, label: &str, text: &str, width: u16) -> Line<'static> {
        let active = self.focus == focus;
        let selected = active && self.selected;
        let width = usize::from(width).saturating_sub(15);
        let value = field_value(text, active, selected, self.cursor, width);
        let style = if active { SELECTION } else { Style::default() };
        Line::from(vec![
            Span::styled(
                format!("{label:<14} "),
                if active { EMPHASIS } else { Style::default() },
            ),
            Span::styled(value, style),
        ])
    }

    fn render_sites(&self, frame: &mut Frame, area: Rect) {
        let rows = self
            .sites
            .iter()
            .map(|site| format!("{} {}", site.reference, site.display_name));
        render_list(
            frame,
            area,
            " Local matches ",
            self.site_index,
            self.focus == Focus::Matches,
            rows,
        );
    }

    fn render_visits(&self, frame: &mut Frame, area: Rect) {
        let rows = self.sessions.iter().map(|s| {
            let stamp = s
                .started_at
                .as_ref()
                .and_then(|t| OffsetDateTime::from_unix_timestamp(t.seconds).ok())
                .map_or_else(String::new, |start| {
                    let date = if area.width < 52 {
                        format!("{:02}-{:02}", u8::from(start.month()), start.day())
                    } else {
                        qsoripper_core::utc::format_date(start)
                    };
                    format!("{date} {}", qsoripper_core::utc::format_minutes(start))
                });
            format!("{stamp} {}", heading(s, true))
        });
        let title = if self.next_page.is_some() || self.offset > 0 {
            " Visits UTC  PgUp/PgDn "
        } else {
            " Visits UTC "
        };
        render_list(
            frame,
            area,
            title,
            self.index,
            self.focus == Focus::Visits,
            rows,
        );
    }

    fn render_detail(&self, app: &App, frame: &mut Frame, area: Rect) {
        let (first, second, third) = self.session().map_or_else(
            || {
                (
                    "No visit selected".to_string(),
                    String::new(),
                    String::new(),
                )
            },
            |s| {
                (
                    summary(
                        s,
                        self.count.or_else(|| {
                            app.portable
                                .state
                                .session
                                .as_ref()
                                .filter(|v| v.session_id == s.session_id)
                                .and(app.portable.state.qso_count)
                        }),
                    ),
                    format!("{}  {}", location(s), s.notes.replace(['\r', '\n'], " ")),
                    format!("ID {}  {}", s.session_id, s.references.join(",")),
                )
            },
        );
        let fourth = if self.focus == Focus::Export {
            self.line(Focus::Export, "New ADIF file", &self.output, area.width)
        } else if let Some(record) = &app.editing_source_record {
            Line::from(format!(
                "{}  Visit {}  {}",
                record.worked_callsign,
                record.activation_session_id.as_deref().unwrap_or("none"),
                app.form.local_sites
            ))
        } else if let Some(site) = self.sites.get(self.site_index) {
            Line::from(format!(
                "{}  {}  {}  {}",
                site.reference, site.grid, site.region, site.display_name
            ))
        } else {
            Line::raw("")
        };
        let message = if let Some(link) = &self.confirm {
            let prompt = if link.session_id.is_some() {
                "Assign to visit? Replace local refs for the listed programs. Y / N"
            } else {
                "Detach contact? Keep local references. Y / N"
            };
            Line::styled(prompt, SELECTION)
        } else if self.focus == Focus::Local
            && !self.refs.trim().is_empty()
            && self.message.is_empty()
        {
            let hint = super::Sites::parse(&self.refs)
                .and_then(|s| s.for_visit(self.program()))
                .map_or_else(
                    |e| e,
                    |_| "F6 starts a visit. Use the selected program for location. Add both here.",
                );
            Line::styled(hint, EMPHASIS)
        } else {
            Line::styled(self.message.as_str(), EMPHASIS)
        };
        frame.render_widget(
            Paragraph::new(vec![
                Line::styled(first, EMPHASIS),
                Line::raw(second),
                Line::raw(third),
                fourth,
                message,
            ]),
            area,
        );
    }
}

fn render_list(
    frame: &mut Frame,
    area: Rect,
    title: &'static str,
    index: usize,
    active: bool,
    rows: impl Iterator<Item = String>,
) {
    let block =
        Block::bordered()
            .title(title)
            .title_style(if active { SELECTION } else { EMPHASIS });
    let height = usize::from(block.inner(area).height);
    let skip = (index + 1).saturating_sub(height);
    let lines = rows
        .enumerate()
        .skip(skip)
        .take(height)
        .map(|(i, text)| {
            if index == i {
                Line::styled(
                    format!("> {text}"),
                    if active { SELECTION } else { EMPHASIS },
                )
            } else {
                Line::raw(format!("  {text}"))
            }
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(lines).block(block), area);
}
