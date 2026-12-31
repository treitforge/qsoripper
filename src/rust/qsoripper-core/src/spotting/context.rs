use super::{parse::valid_call, SpotMonitor, SpotQuery};
use crate::{
    domain::activity::{valid_pota, valid_sota},
    proto::qsoripper::{
        domain::{Band, Mode, QsoRecord, Spot, SpotSource},
        services::{GetSpotContextResponse, SpotFilter},
    },
    rig_control::band_mapping::frequency_hz_to_band,
    utc::from_timestamp,
};
use time::OffsetDateTime;

/// Check the bounded identity before reading any QSO history.
/// # Errors
/// Reject missing or non-portable selections.
pub fn validate_selection(spot: Option<&Spot>) -> Result<&Spot, &'static str> {
    let s = spot.ok_or("Select a park or summit.")?;
    let valid = match s.source() {
        SpotSource::Pota => {
            (1..=32).contains(&s.references.len()) && s.references.iter().all(|r| valid_pota(r))
        }
        SpotSource::Sota => {
            s.references.len() == 1 && s.references.first().is_some_and(|r| valid_sota(r))
        }
        _ => false,
    };
    if !valid
        || !valid_call(&s.callsign)
        || s.callsign != s.callsign.to_ascii_uppercase()
        || s.mode.len() > 16
        || s.frequency_hz == 0
        || s.band != i32::from(frequency_hz_to_band(s.frequency_hz))
        || s.spotted_at.as_ref().and_then(from_timestamp).is_none()
    {
        return Err("Invalid spot selection.");
    }
    Ok(s)
}

fn same(a: &Spot, b: &Spot) -> bool {
    a.source == b.source
        && a.callsign == b.callsign
        && a.frequency_hz == b.frequency_hz
        && a.spotted_at == b.spotted_at
        && a.references == b.references
        && a.mode == b.mode
        && a.mode_inferred == b.mode_inferred
}

fn radio_mode(s: &Spot) -> &str {
    if s.mode_inferred {
        return "";
    }
    match s.mode.as_str() {
        "CW" | "CWR" | "USB" | "LSB" | "FM" | "AM" | "RTTY" => &s.mode,
        "SSB" if s.frequency_hz < 10_000_000 && s.band() != Band::Band60m => "LSB",
        "SSB" => "USB",
        _ => "",
    }
}

fn same_mode(s: &Spot, qso: &QsoRecord) -> bool {
    match s.mode.as_str() {
        "USB" | "LSB" | "SSB" => qso.mode() == Mode::Ssb,
        "CW" | "CWR" => qso.mode() == Mode::Cw,
        "FT4" => qso.mode() == Mode::Mfsk && qso.submode.as_deref() == Some("FT4"),
        "PSK31" => qso.mode() == Mode::Psk && qso.submode.as_deref() == Some("PSK31"),
        "FM" => qso.mode() == Mode::Fm,
        "AM" => qso.mode() == Mode::Am,
        "RTTY" => qso.mode() == Mode::Rtty,
        "FT8" => qso.mode() == Mode::Ft8,
        _ => false,
    }
}

fn same_site_today(s: &Spot, qso: &QsoRecord, now: OffsetDateTime) -> bool {
    qso.utc_timestamp
        .as_ref()
        .and_then(from_timestamp)
        .is_some_and(|t| t.date() == now.date())
        && s.references
            .iter()
            .any(|r| qso.pota_refs.contains(r) || qso.sota_ref.as_ref() == Some(r))
}

/// Resolve a selection against the current feed. All tune parameters come from the engine.
/// A second program is only a suggestion, never proof that two reports are one contact.
#[must_use]
pub fn spot_context(
    monitor: &SpotMonitor,
    selected: &Spot,
    history: &[QsoRecord],
    session: Option<&str>,
    enabled: bool,
    now: OffsetDateTime,
) -> GetSpotContextResponse {
    let mut result = GetSpotContextResponse {
        tuning_enabled: enabled,
        activation_session_id: session.unwrap_or_default().to_owned(),
        ..Default::default()
    };
    for qso in history
        .iter()
        .filter(|q| q.worked_callsign.eq_ignore_ascii_case(&selected.callsign))
    {
        result.worked_before = true;
        let this_visit = session.is_some() && qso.activation_session_id.as_deref() == session;
        result.worked_this_visit |= this_visit;
        result.possible_duplicate |= qso.band == selected.band
            && same_mode(selected, qso)
            && (this_visit || (session.is_none() && same_site_today(selected, qso, now)));
    }
    let Ok(query) = SpotQuery::new(
        Some(SpotFilter {
            callsign_pattern: selected.callsign.clone(),
            max_age_seconds: 900,
            limit: 1000,
            ..Default::default()
        }),
        &[SpotSource::Pota, SpotSource::Sota],
    ) else {
        return result;
    };
    let snapshot = monitor.snapshot(&query, None, now);
    let Some(current) = snapshot
        .spots
        .iter()
        .find(|s| !s.stale && same(s, selected))
    else {
        return result;
    };
    result.current = true;
    radio_mode(current).clone_into(&mut result.radio_mode);
    let mut pairs = snapshot.spots.iter().filter(|s| {
        !s.stale
            && s.source != current.source
            && s.frequency_hz == current.frequency_hz
            && !s.mode.is_empty()
            && s.mode == current.mode
            && s.age_seconds.abs_diff(current.age_seconds) < 120
    });
    if let Some(other) = pairs.next() {
        if pairs.next().is_none() {
            result.companion = Some(other.clone());
        }
    }
    result
}
