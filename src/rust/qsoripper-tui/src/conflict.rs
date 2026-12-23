//! Operator review of protected QSO update conflicts.

use qsoripper_core::proto::qsoripper::{
    domain::QsoRecord,
    services::{QsoMergeChoice, QsoMergeConflict, QsoMergeResolution},
};

use crate::form::LogForm;
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    widgets::{Block, Clear, Paragraph, Wrap},
    Frame,
};

pub(crate) struct ConflictReview {
    pub(crate) base: QsoRecord,
    pub(crate) desired: QsoRecord,
    pub(crate) current: QsoRecord,
    pub(crate) groups: Vec<qsoripper_core::proto::qsoripper::services::QsoMergeConflictGroup>,
    pub(crate) choices: Vec<Option<QsoMergeChoice>>,
    pub(crate) selected: usize,
    pub(crate) scroll: u16,
    pub(crate) saved_form: LogForm,
    pub(crate) editing_id: Option<String>,
    pub(crate) generation: u64,
}

impl ConflictReview {
    pub(crate) fn new(
        base: QsoRecord,
        desired: QsoRecord,
        conflict: QsoMergeConflict,
        saved_form: LogForm,
        editing_id: Option<String>,
        generation: u64,
    ) -> anyhow::Result<Self> {
        let current = conflict
            .current_qso
            .ok_or_else(|| anyhow::anyhow!("Conflict has no current QSO"))?;
        anyhow::ensure!(
            base.local_id == current.local_id && base.local_id == desired.local_id,
            "Conflict belongs to a different QSO"
        );
        let mut fields = std::collections::HashSet::new();
        let mut keys = std::collections::HashSet::new();
        for group in &conflict.groups {
            anyhow::ensure!(
                !group.field_paths.is_empty(),
                "Conflict group has no fields"
            );
            if group.extra_field_keys.is_empty() {
                for path in &group.field_paths {
                    anyhow::ensure!(
                        field_value(&base, path).is_some(),
                        "Unknown conflict field: {path}"
                    );
                    anyhow::ensure!(fields.insert(path.clone()), "Duplicate conflict field");
                }
            } else {
                anyhow::ensure!(
                    group.field_paths == ["extra_fields"],
                    "Invalid extra field group"
                );
                for key in &group.extra_field_keys {
                    anyhow::ensure!(keys.insert(key.clone()), "Duplicate extra field conflict");
                }
            }
        }
        let choices = vec![None; conflict.groups.len()];
        Ok(Self {
            base,
            desired,
            current,
            groups: conflict.groups,
            choices,
            selected: 0,
            scroll: 0,
            saved_form,
            editing_id,
            generation,
        })
    }

    pub(crate) fn resolutions(&self) -> Option<Vec<QsoMergeResolution>> {
        self.groups
            .iter()
            .zip(&self.choices)
            .map(|(group, choice)| {
                choice.map(|choice| QsoMergeResolution {
                    group: Some(group.clone()),
                    choice: choice.into(),
                })
            })
            .collect()
    }
}

/// Return an escaped representation so whitespace, newlines and absence remain visible.
#[allow(deprecated)]
pub(crate) fn field_value(qso: &QsoRecord, path: &str) -> Option<String> {
    macro_rules! fields {
        ($($name:ident),+ $(,)?) => {
            match path { $(stringify!($name) => Some(format!("{:?}", qso.$name)),)+ _ => None }
        };
    }
    fields!(
        worked_callsign,
        band,
        frequency_hz,
        frequency_khz,
        mode,
        submode,
        band_rx,
        frequency_rx_hz,
        frequency_rx_khz,
        utc_timestamp,
        utc_end_timestamp,
        rst_sent,
        rst_received,
        tx_power,
        qsl_sent_status,
        qsl_received_status,
        eqsl_sent,
        eqsl_received,
        qsl_sent_date,
        qsl_received_date,
        worked_operator_callsign,
        worked_operator_name,
        worked_grid,
        worked_country,
        worked_dxcc,
        worked_state,
        worked_cq_zone,
        worked_itu_zone,
        worked_county,
        worked_iota,
        worked_continent,
        worked_arrl_section,
        skcc,
        contest_id,
        serial_sent,
        serial_received,
        exchange_sent,
        exchange_received,
        prop_mode,
        sat_name,
        sat_mode,
        notes,
        comment,
        worked_latitude,
        worked_longitude,
        worked_altitude_meters,
        worked_gridsquare_ext,
        owner_callsign,
        qso_complete,
        cw_decode_rx_wpm,
        cw_decode_transcript
    )
}

pub(crate) fn render(
    frame: &mut Frame,
    area: Rect,
    review: &ConflictReview,
    saving: bool,
    status: Option<&str>,
) {
    frame.render_widget(Clear, area);
    let block = Block::bordered().title(" QSO edit conflict ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let chunks = Layout::vertical([
        Constraint::Length(2),
        Constraint::Fill(1),
        Constraint::Length(2),
    ])
    .split(inner);
    let Some(header) = chunks.first().copied() else {
        return;
    };
    let Some(body) = chunks.get(1).copied() else {
        return;
    };
    let Some(footer) = chunks.get(2).copied() else {
        return;
    };
    if review.groups.is_empty() {
        frame.render_widget(Paragraph::new("The QSO changed again. Your draft is unchanged.\nPress Esc, then save again to review the latest state."), header);
        return;
    }
    let Some(group) = review.groups.get(review.selected) else {
        return;
    };
    let selected = review.choices.get(review.selected).copied().flatten();
    frame.render_widget(
        Paragraph::new(format!(
            "Conflict {}/{}   Choice: {}",
            review.selected + 1,
            review.groups.len(),
            match selected {
                Some(QsoMergeChoice::Current) => "Current",
                Some(QsoMergeChoice::Draft) => "Yours",
                _ => "Not selected",
            }
        ))
        .style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        header,
    );
    let mut text = String::new();
    if group.extra_field_keys.is_empty() {
        for field in &group.field_paths {
            append_values(
                &mut text,
                field,
                field_value(&review.base, field).as_deref(),
                field_value(&review.current, field).as_deref(),
                field_value(&review.desired, field).as_deref(),
            );
        }
    } else {
        for key in &group.extra_field_keys {
            append_values(
                &mut text,
                &format!("Extra field {key:?}"),
                Some(&format!("{:?}", review.base.extra_fields.get(key))),
                Some(&format!("{:?}", review.current.extra_fields.get(key))),
                Some(&format!("{:?}", review.desired.extra_fields.get(key))),
            );
        }
    }
    frame.render_widget(
        Paragraph::new(text)
            .wrap(Wrap { trim: false })
            .scroll((review.scroll, 0)),
        body,
    );
    let hint = if saving {
        "Saving resolution..."
    } else {
        status.unwrap_or("Up/Down: group   PgUp/PgDn: scroll   1: current   2: yours\nEnter: apply all choices   Esc: cancel (keep draft)")
    };
    frame.render_widget(Paragraph::new(hint).wrap(Wrap { trim: true }), footer);
}

fn append_values(
    out: &mut String,
    label: &str,
    base: Option<&str>,
    current: Option<&str>,
    desired: Option<&str>,
) {
    use std::fmt::Write;
    let _ = writeln!(
        out,
        "{label}\n  Original: {}\n  Current:  {}\n  Yours:    {}\n",
        base.unwrap_or("<unavailable>"),
        current.unwrap_or("<unavailable>"),
        desired.unwrap_or("<unavailable>")
    );
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use qsoripper_core::proto::qsoripper::services::QsoMergeConflictGroup;

    #[test]
    fn requires_explicit_choice_and_preserves_map_absence() {
        let mut base = QsoRecord {
            local_id: "q1".into(),
            ..Default::default()
        };
        base.extra_fields.insert("X".into(), "\n=雪 ".into());
        let current = QsoRecord {
            local_id: "q1".into(),
            ..Default::default()
        };
        let conflict = QsoMergeConflict {
            current_qso: Some(current),
            groups: vec![QsoMergeConflictGroup {
                field_paths: vec!["extra_fields".into()],
                extra_field_keys: vec!["X".into()],
            }],
        };
        let mut review = ConflictReview::new(
            base.clone(),
            base,
            conflict,
            LogForm::new(),
            Some("q1".into()),
            1,
        )
        .unwrap();
        assert!(review.resolutions().is_none());
        *review.choices.first_mut().unwrap() = Some(QsoMergeChoice::Current);
        assert_eq!(
            review.resolutions().unwrap().first().unwrap().choice,
            i32::from(QsoMergeChoice::Current)
        );
        assert!(!review.current.extra_fields.contains_key("X"));
    }

    #[test]
    fn extra_field_choice_retains_unrelated_keys_and_scopes_the_resolution() {
        let mut base = QsoRecord {
            local_id: "q1".into(),
            ..Default::default()
        };
        base.extra_fields.insert("X".into(), "original".into());
        let mut current = base.clone();
        current.extra_fields.insert("X".into(), "remote".into());
        current
            .extra_fields
            .insert("REMOTE_ONLY".into(), "keep".into());
        let mut desired = base.clone();
        desired.extra_fields.insert("X".into(), "local".into());
        desired
            .extra_fields
            .insert("LOCAL_ONLY".into(), "keep".into());
        let group = QsoMergeConflictGroup {
            field_paths: vec!["extra_fields".into()],
            extra_field_keys: vec!["X".into()],
        };
        let conflict = QsoMergeConflict {
            current_qso: Some(current.clone()),
            groups: vec![group.clone()],
        };
        let mut review = ConflictReview::new(
            base,
            desired.clone(),
            conflict,
            LogForm::new(),
            Some("q1".into()),
            1,
        )
        .unwrap();
        *review.choices.first_mut().unwrap() = Some(QsoMergeChoice::Draft);
        let resolution = review.resolutions().unwrap().remove(0);
        assert_eq!(resolution.group, Some(group));
        assert_eq!(resolution.choice, i32::from(QsoMergeChoice::Draft));
        assert_eq!(
            review
                .current
                .extra_fields
                .get("REMOTE_ONLY")
                .map(String::as_str),
            Some("keep")
        );
        assert_eq!(
            review
                .desired
                .extra_fields
                .get("LOCAL_ONLY")
                .map(String::as_str),
            Some("keep")
        );
    }

    #[test]
    fn conflict_screen_shows_original_current_and_draft_at_minimum_size() {
        use ratatui::{backend::TestBackend, Terminal};
        let mut base = QsoRecord {
            local_id: "q1".into(),
            comment: Some("before".into()),
            ..Default::default()
        };
        let mut current = base.clone();
        current.comment = Some("remote".into());
        let mut desired = base.clone();
        desired.comment = Some("local".into());
        let conflict = QsoMergeConflict {
            current_qso: Some(current),
            groups: vec![QsoMergeConflictGroup {
                field_paths: vec!["comment".into()],
                extra_field_keys: Vec::new(),
            }],
        };
        let review = ConflictReview::new(
            std::mem::take(&mut base),
            desired,
            conflict,
            LogForm::new(),
            Some("q1".into()),
            1,
        )
        .unwrap();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| render(frame, frame.area(), &review, false, None))
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert!(text.contains("Original: Some(\"before\")"));
        assert!(text.contains("Current:  Some(\"remote\")"));
        assert!(text.contains("Yours:    Some(\"local\")"));
        assert!(text.contains("Esc: cancel"));
    }

    #[test]
    fn rejects_unknown_and_engine_owned_conflict_fields() {
        let qso = QsoRecord {
            local_id: "q1".into(),
            ..Default::default()
        };
        for name in ["station_callsign", "future_field"] {
            let conflict = QsoMergeConflict {
                current_qso: Some(qso.clone()),
                groups: vec![QsoMergeConflictGroup {
                    field_paths: vec![name.into()],
                    extra_field_keys: Vec::new(),
                }],
            };
            assert!(ConflictReview::new(
                qso.clone(),
                qso.clone(),
                conflict,
                LogForm::new(),
                Some("q1".into()),
                0
            )
            .is_err());
        }
    }
}
