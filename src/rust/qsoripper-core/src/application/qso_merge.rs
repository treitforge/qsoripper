//! Three-way merge for caller-owned QSO fields.

use std::collections::BTreeSet;

use crate::domain::qso::optional_double_semantically_equal;
use crate::proto::qsoripper::domain::QsoRecord;
use crate::proto::qsoripper::services::{
    QsoMergeChoice, QsoMergeConflictGroup, QsoMergeResolution,
};

/// Merge the client's changes into the latest record without losing concurrent edits.
pub(super) fn merge_qso(
    base: &QsoRecord,
    desired: &QsoRecord,
    current: &QsoRecord,
) -> Result<QsoRecord, Vec<QsoMergeConflictGroup>> {
    let (merged, conflicts) = merge_candidate(base, desired, current);
    if conflicts.is_empty() {
        Ok(merged)
    } else {
        Err(conflicts)
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the complete contract field list stays together"
)]
#[allow(deprecated)]
fn merge_candidate(
    base: &QsoRecord,
    desired: &QsoRecord,
    current: &QsoRecord,
) -> (QsoRecord, Vec<QsoMergeConflictGroup>) {
    let mut merged = current.clone();
    let mut conflicts = Vec::new();

    macro_rules! group {
        ($label:expr, $($field:ident),+ $(,)?) => {{
            let desired_changed = false $(|| desired.$field != base.$field)+;
            let current_changed = false $(|| current.$field != base.$field)+;
            let same = true $(&& current.$field == desired.$field)+;
            if desired_changed && current_changed && !same {
                conflicts.push(QsoMergeConflictGroup {
                    field_paths: vec![$(stringify!($field).to_string()),+],
                    extra_field_keys: Vec::new(),
                });
            } else if desired_changed {
                $(merged.$field.clone_from(&desired.$field);)+
            }
        }};
    }
    macro_rules! fields {
        ($($field:ident),+ $(,)?) => { $(group!(stringify!($field), $field);)+ };
    }

    // The callsign identifies the station represented by these lookup fields.
    let desired_call_changed = desired.worked_callsign != base.worked_callsign;
    let current_call_changed = current.worked_callsign != base.worked_callsign;
    macro_rules! enrichment_changed {
        ($record:expr) => {
            $record.worked_operator_callsign != base.worked_operator_callsign
                || $record.worked_operator_name != base.worked_operator_name
                || $record.worked_grid != base.worked_grid
                || $record.worked_country != base.worked_country
                || $record.worked_dxcc != base.worked_dxcc
                || $record.worked_state != base.worked_state
                || $record.worked_cq_zone != base.worked_cq_zone
                || $record.worked_itu_zone != base.worked_itu_zone
                || $record.worked_county != base.worked_county
                || $record.worked_iota != base.worked_iota
                || $record.worked_continent != base.worked_continent
                || $record.worked_arrl_section != base.worked_arrl_section
                || $record.skcc != base.skcc
                || !optional_double_semantically_equal(
                    $record.worked_latitude,
                    base.worked_latitude,
                )
                || !optional_double_semantically_equal(
                    $record.worked_longitude,
                    base.worked_longitude,
                )
                || !optional_double_semantically_equal(
                    $record.worked_altitude_meters,
                    base.worked_altitude_meters,
                )
                || $record.worked_gridsquare_ext != base.worked_gridsquare_ext
                || $record.pota_refs != base.pota_refs
                || $record.sota_ref != base.sota_ref
        };
    }
    let cross_station_conflict = desired.worked_callsign != current.worked_callsign
        && ((desired_call_changed && enrichment_changed!(current))
            || (current_call_changed && enrichment_changed!(desired)));
    group!("worked_callsign", worked_callsign);
    group!("band/frequency", band, frequency_hz, frequency_khz);
    group!("mode/submode", mode, submode);
    group!(
        "receive band/frequency",
        band_rx,
        frequency_rx_hz,
        frequency_rx_khz
    );
    group!("start/end time", utc_timestamp, utc_end_timestamp);
    fields!(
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
        worked_gridsquare_ext,
        owner_callsign,
        qso_complete,
        cw_decode_rx_wpm,
        cw_decode_transcript,
        my_pota_refs,
        pota_refs,
        my_sota_ref,
        sota_ref,
    );

    macro_rules! double_field {
        ($field:ident) => {{
            let desired_changed = !optional_double_semantically_equal(desired.$field, base.$field);
            let current_changed = !optional_double_semantically_equal(current.$field, base.$field);
            if desired_changed
                && current_changed
                && !optional_double_semantically_equal(desired.$field, current.$field)
            {
                conflicts.push(QsoMergeConflictGroup {
                    field_paths: vec![stringify!($field).to_string()],
                    extra_field_keys: Vec::new(),
                });
            } else if desired_changed {
                merged.$field = desired.$field;
            }
        }};
    }
    double_field!(worked_latitude);
    double_field!(worked_longitude);
    double_field!(worked_altitude_meters);

    let keys: BTreeSet<_> = base
        .extra_fields
        .keys()
        .chain(desired.extra_fields.keys())
        .chain(current.extra_fields.keys())
        .collect();
    for key in keys {
        let old = base.extra_fields.get(key);
        let requested = desired.extra_fields.get(key);
        let stored = current.extra_fields.get(key);
        if requested != old {
            if stored != old && stored != requested {
                conflicts.push(QsoMergeConflictGroup {
                    field_paths: vec!["extra_fields".to_string()],
                    extra_field_keys: vec![key.clone()],
                });
            } else if let Some(value) = requested {
                merged.extra_fields.insert(key.clone(), value.clone());
            } else {
                merged.extra_fields.remove(key);
            }
        }
    }
    if cross_station_conflict {
        let station_paths = [
            "worked_callsign",
            "worked_operator_callsign",
            "worked_operator_name",
            "worked_grid",
            "worked_country",
            "worked_dxcc",
            "worked_state",
            "worked_cq_zone",
            "worked_itu_zone",
            "worked_county",
            "worked_iota",
            "worked_continent",
            "worked_arrl_section",
            "skcc",
            "worked_latitude",
            "worked_longitude",
            "worked_altitude_meters",
            "worked_gridsquare_ext",
            "pota_refs",
            "sota_ref",
        ];
        conflicts.retain(|group| {
            !group
                .field_paths
                .iter()
                .any(|path| station_paths.contains(&path.as_str()))
        });
        conflicts.push(QsoMergeConflictGroup {
            field_paths: station_paths.into_iter().map(str::to_string).collect(),
            extra_field_keys: Vec::new(),
        });
    }
    conflicts.sort_by(|a, b| {
        a.field_paths
            .cmp(&b.field_paths)
            .then(a.extra_field_keys.cmp(&b.extra_field_keys))
    });
    conflicts.dedup();
    (merged, conflicts)
}

/// Apply a complete set of choices to conflicts for the exact current record.
#[allow(deprecated)]
pub(super) fn resolve_qso(
    base: &QsoRecord,
    desired: &QsoRecord,
    current: &QsoRecord,
    resolutions: &[QsoMergeResolution],
) -> Result<QsoRecord, &'static str> {
    let (mut merged, conflicts) = merge_candidate(base, desired, current);
    if resolutions.len() != conflicts.len() {
        return Err("A choice is required for every conflict group.");
    }
    for conflict in &conflicts {
        let matching: Vec<_> = resolutions
            .iter()
            .filter(|r| r.group.as_ref() == Some(conflict))
            .collect();
        if matching.len() != 1 {
            return Err("Each conflict group must have exactly one choice.");
        }
        let Some(resolution) = matching.first() else {
            return Err("A conflict choice is missing.");
        };
        let source = match QsoMergeChoice::try_from(resolution.choice) {
            Ok(QsoMergeChoice::Current) => current,
            Ok(QsoMergeChoice::Draft) => desired,
            _ => return Err("The conflict choice is invalid."),
        };
        if !conflict.extra_field_keys.is_empty() {
            for key in &conflict.extra_field_keys {
                if let Some(value) = source.extra_fields.get(key) {
                    merged.extra_fields.insert(key.clone(), value.clone());
                } else {
                    merged.extra_fields.remove(key);
                }
            }
            continue;
        }
        macro_rules! apply_field {
            ($path:expr, $($field:ident),+ $(,)?) => {
                match $path {
                    $(stringify!($field) => merged.$field.clone_from(&source.$field),)+
                    _ => return Err("The conflict field is invalid."),
                }
            };
        }
        for path in &conflict.field_paths {
            apply_field!(
                path.as_str(),
                worked_callsign,
                utc_timestamp,
                utc_end_timestamp,
                band,
                frequency_hz,
                frequency_khz,
                mode,
                submode,
                frequency_rx_hz,
                frequency_rx_khz,
                band_rx,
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
                cw_decode_transcript,
                my_pota_refs,
                pota_refs,
                my_sota_ref,
                sota_ref,
            );
        }
    }
    Ok(merged)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn merges_disjoint_fields_and_map_changes() {
        let mut base = QsoRecord {
            local_id: "id".into(),
            worked_callsign: "K1ABC".into(),
            ..Default::default()
        };
        base.extra_fields.insert("A".into(), "one".into());
        let mut desired = base.clone();
        desired.comment = Some("comment".into());
        desired.extra_fields.insert("B".into(), "two\nlines".into());
        let mut current = base.clone();
        current.notes = Some("other".into());
        current.extra_fields.remove("A");
        let result = merge_qso(&base, &desired, &current).unwrap();
        assert_eq!(result.comment.as_deref(), Some("comment"));
        assert_eq!(result.notes.as_deref(), Some("other"));
        assert!(!result.extra_fields.contains_key("A"));
        assert_eq!(
            result.extra_fields.get("B").map(String::as_str),
            Some("two\nlines")
        );
    }

    #[test]
    fn keeps_local_and_worked_activity_edits_separate() {
        let base = QsoRecord {
            worked_callsign: "K1ABC".into(),
            ..Default::default()
        };
        let desired = QsoRecord {
            pota_refs: vec!["US-4321".into(), "US-1234".into()],
            ..base.clone()
        };
        let current = QsoRecord {
            my_sota_ref: Some("W7O/CC-001".into()),
            ..base.clone()
        };
        let result = merge_qso(&base, &desired, &current).unwrap();
        assert_eq!(result.pota_refs, desired.pota_refs);
        assert_eq!(result.my_sota_ref, current.my_sota_ref);
        let changed = QsoRecord {
            worked_callsign: "K1XYZ".into(),
            ..base.clone()
        };
        assert!(merge_qso(&base, &desired, &changed).is_err());
        let mut reordered = desired.clone();
        reordered.pota_refs.reverse();
        assert!(merge_qso(&base, &desired, &reordered).is_err());
    }

    #[test]
    fn rejects_divergent_changes_and_accepts_convergent_changes() {
        let base = QsoRecord::default();
        let desired = QsoRecord {
            comment: Some(String::new()),
            ..base.clone()
        };
        let different = QsoRecord {
            comment: Some("other".into()),
            ..base.clone()
        };
        assert!(merge_qso(&base, &desired, &different).is_err());
        assert_eq!(
            merge_qso(&base, &desired, &desired).unwrap().comment,
            Some(String::new())
        );
    }

    #[test]
    fn refuses_cross_station_enrichment_but_merges_same_station_changes() {
        let base = QsoRecord {
            worked_callsign: "K1ABC".into(),
            ..Default::default()
        };
        let desired = QsoRecord {
            worked_callsign: "K1XYZ".into(),
            ..base.clone()
        };
        let current = QsoRecord {
            worked_grid: Some("FN31".into()),
            ..base.clone()
        };
        assert!(merge_qso(&base, &desired, &current).is_err());
        let same_call = QsoRecord {
            worked_callsign: "K1XYZ".into(),
            worked_grid: Some("FN31".into()),
            ..base.clone()
        };
        assert_eq!(
            merge_qso(&base, &desired, &same_call)
                .unwrap()
                .worked_grid
                .as_deref(),
            Some("FN31")
        );
    }

    #[test]
    fn coupled_frequency_and_mode_fields_conflict() {
        let base = QsoRecord::default();
        let desired = QsoRecord {
            band: 1,
            mode: 1,
            ..base.clone()
        };
        let current = QsoRecord {
            frequency_hz: Some(7_100_000),
            submode: Some("FT4".into()),
            ..base.clone()
        };
        let errors = merge_qso(&base, &desired, &current).unwrap_err();
        assert!(errors
            .iter()
            .any(|group| group.field_paths == ["band", "frequency_hz", "frequency_khz"]));
        assert!(errors
            .iter()
            .any(|group| group.field_paths == ["mode", "submode"]));
    }

    #[test]
    fn resolves_each_map_key_without_losing_independent_changes() {
        let mut base = QsoRecord::default();
        base.extra_fields.insert("KEY".into(), "old".into());
        let mut desired = base.clone();
        desired.extra_fields.insert("KEY".into(), "draft".into());
        desired.comment = Some("my note".into());
        let mut current = base.clone();
        current.extra_fields.insert("KEY".into(), "current".into());
        current.notes = Some("other note".into());
        let groups = merge_qso(&base, &desired, &current).unwrap_err();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].extra_field_keys, ["KEY"]);
        let resolutions = vec![QsoMergeResolution {
            group: Some(groups[0].clone()),
            choice: QsoMergeChoice::Draft as i32,
        }];
        let merged = resolve_qso(&base, &desired, &current, &resolutions).unwrap();
        assert_eq!(
            merged.extra_fields.get("KEY").map(String::as_str),
            Some("draft")
        );
        assert_eq!(merged.comment.as_deref(), Some("my note"));
        assert_eq!(merged.notes.as_deref(), Some("other note"));
        assert!(resolve_qso(&base, &desired, &current, &[]).is_err());
        assert!(resolve_qso(
            &base,
            &desired,
            &current,
            &[resolutions[0].clone(), resolutions[0].clone()]
        )
        .is_err());
    }

    #[test]
    fn current_choice_restores_whole_cross_station_group() {
        let base = QsoRecord {
            worked_callsign: "K1ABC".into(),
            ..Default::default()
        };
        let desired = QsoRecord {
            worked_callsign: "K1XYZ".into(),
            worked_country: Some("draft".into()),
            ..base.clone()
        };
        let current = QsoRecord {
            worked_grid: Some("FN31".into()),
            ..base.clone()
        };
        let groups = merge_qso(&base, &desired, &current).unwrap_err();
        let choices = vec![QsoMergeResolution {
            group: Some(groups[0].clone()),
            choice: QsoMergeChoice::Current as i32,
        }];
        let merged = resolve_qso(&base, &desired, &current, &choices).unwrap();
        assert_eq!(merged.worked_callsign, "K1ABC");
        assert_eq!(merged.worked_grid.as_deref(), Some("FN31"));
        assert_eq!(merged.worked_country, None);
    }
}
