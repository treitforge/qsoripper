use crate::{
    domain::activity::{valid_pota, valid_sota},
    geodesy::{maidenhead_to_geopoint, validate_point},
    proto::qsoripper::domain::{GeoPoint, Spot, SpotSource},
    rig_control::band_mapping::frequency_hz_to_band,
    utc::{from_timestamp, to_timestamp},
};
use serde_json::Value;
use std::collections::HashMap;
use time::{format_description::well_known::Rfc3339, OffsetDateTime, Time};

/// Providers without an offset report UTC.
#[must_use]
pub fn stamp(value: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(value, &Rfc3339)
        .or_else(|_| OffsetDateTime::parse(&format!("{value}Z"), &Rfc3339))
        .ok()
}

/// Convert a provider frequency to whole Hz without rounding sub-Hz input.
#[must_use]
pub fn frequency(freq: &Value, places: u32) -> Option<u64> {
    let number = freq
        .as_str()
        .map_or_else(|| freq.to_string(), |s| s.trim().to_owned());
    let (whole, fraction) = number.split_once('.').unwrap_or((&number, ""));
    let fraction = fraction.trim_end_matches('0');
    let digits = u32::try_from(fraction.len()).ok()?;
    if digits > places
        || places > 9
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let sub = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u64>().ok()?
    };
    whole
        .parse::<u64>()
        .ok()?
        .checked_mul(10u64.pow(places))?
        .checked_add(sub * 10u64.pow(places - digits))
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
}

fn clean(value: &str, max: usize) -> String {
    value
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(max)
        .collect()
}

pub(super) fn valid_call(s: &str) -> bool {
    (2..=32).contains(&s.len())
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'/')
        && s.bytes().any(|b| b.is_ascii_digit())
        && s.bytes().any(|b| b.is_ascii_alphabetic())
}

fn infer(comment: &str) -> String {
    let mut found = "";
    let words = comment.to_ascii_uppercase();
    for word in words.split(|c: char| !c.is_ascii_alphanumeric()) {
        if matches!(
            word,
            "CW" | "SSB" | "USB" | "LSB" | "FM" | "AM" | "FT8" | "FT4" | "RTTY" | "PSK31"
        ) {
            if !found.is_empty() && found != word {
                return String::new();
            }
            found = word;
        }
    }
    found.to_owned()
}

fn spot(
    source: SpotSource,
    call: &str,
    hz: u64,
    at: OffsetDateTime,
    raw: &str,
    comment: &str,
    spotter: &str,
) -> Option<Spot> {
    if !valid_call(call) || !(1..=7_500_000_000_000).contains(&hz) {
        return None;
    }
    let comment = clean(comment, 256);
    let mut mode = raw.to_ascii_uppercase();
    if mode.len() > 16
        || !mode.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || matches!(
            mode.as_str(),
            "UNKNOWN" | "OTHER" | "UNSPECIFIED" | "N/A" | "-"
        )
    {
        mode.clear();
    }
    let missing = mode.is_empty();
    if missing {
        mode = infer(&comment);
    }
    Some(Spot {
        source: source.into(),
        callsign: call.to_ascii_uppercase(),
        frequency_hz: hz,
        band: frequency_hz_to_band(hz).into(),
        mode_inferred: missing && !mode.is_empty(),
        mode,
        spotted_at: Some(to_timestamp(at)),
        comment,
        spotter: clean(spotter, 32),
        ..Spot::default()
    })
}

fn position(row: &Value, grid: &str) -> Option<GeoPoint> {
    let number = |key| {
        row.get(key)?
            .as_f64()
            .or_else(|| text(row, key).parse().ok())
    };
    let point = number("latitude")
        .zip(number("longitude"))
        .map(|(latitude, longitude)| GeoPoint {
            latitude,
            longitude,
        });
    point
        .filter(|p| validate_point(p).is_ok())
        .or_else(|| maidenhead_to_geopoint(grid).ok())
}

fn portable(
    row: &Value,
    source: SpotSource,
    now: OffsetDateTime,
    stops: &mut HashMap<(String, String), OffsetDateTime>,
) -> Option<Spot> {
    let get = |key| text(row, key);
    let park = source == SpotSource::Pota;
    let (call, site, raw_time, reporter, name, places) = if park {
        if row.get("expire").map_or(Some(1), Value::as_i64)? <= 0
            || !matches!(
                row.get("invalid"),
                None | Some(Value::Null | Value::Bool(false))
            )
        {
            return None;
        }
        (
            get("activator"),
            get("reference"),
            get("spotTime"),
            get("spotter"),
            get("parkName"),
            3,
        )
    } else {
        (
            get("activatorCallsign"),
            get("summitCode"),
            get("timeStamp"),
            get("callsign"),
            get("summitName"),
            6,
        )
    };
    let site = site.to_ascii_uppercase();
    let at = stamp(raw_time)?;
    if at > now
        || !valid_call(call)
        || !(if park {
            valid_pota(&site)
        } else {
            valid_sota(&site)
        })
    {
        return None;
    }
    if !park && get("type").eq_ignore_ascii_case("QRT") {
        let last = stops.entry((call.to_ascii_uppercase(), site)).or_insert(at);
        *last = (*last).max(at);
        return None;
    }
    let hz = frequency(row.get("frequency")?, places)?;
    let mut item = spot(source, call, hz, at, get("mode"), get("comments"), reporter)?;
    item.references.push(site);
    if park {
        for other in get("otherReferences")
            .split(',')
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| valid_pota(s))
        {
            if !item.references.contains(&other) {
                item.references.push(other);
            }
            if item.references.len() == 32 {
                break;
            }
        }
    }
    item.site_name = clean(name, 128);
    item.grid = [get("grid6"), get("grid4")]
        .into_iter()
        .find(|g| maidenhead_to_geopoint(g).is_ok())
        .unwrap_or_default()
        .to_ascii_uppercase();
    item.position = position(row, &item.grid);
    Some(item)
}

fn dx_web(row: &Value) -> Option<Spot> {
    if text(row, "source") != "cluster" {
        return None;
    }
    spot(
        SpotSource::DxWeb,
        text(row, "callsign"),
        frequency(row.get("frequency_mhz")?, 6)?,
        stamp(text(row, "spotted_utc"))?,
        text(row, "mode"),
        text(row, "comment"),
        text(row, "spotter"),
    )
}

pub(super) fn parse(source: SpotSource, data: &[u8], now: OffsetDateTime) -> Option<Vec<Spot>> {
    let root: Value = serde_json::from_slice(data).ok()?;
    let rows = if source == SpotSource::DxWeb {
        if !root.get("ok")?.as_bool()? {
            return None;
        }
        root.get("spots")?.as_array()?
    } else {
        root.as_array()?
    };
    let mut stops = HashMap::new();
    let mut spots: Vec<_> = rows
        .iter()
        .filter_map(|row| {
            if source == SpotSource::DxWeb {
                dx_web(row)
            } else {
                portable(row, source, now, &mut stops)
            }
        })
        .collect();
    spots.retain(|s| {
        let Some(at) = s.spotted_at.as_ref().and_then(from_timestamp) else {
            return false;
        };
        at <= now
            && (now - at).whole_seconds() < 3600
            && s.references.first().is_none_or(|site| {
                stops
                    .get(&(s.callsign.clone(), site.clone()))
                    .is_none_or(|stop| *stop < at)
            })
    });
    Some(spots)
}

pub(super) fn cluster(line: &str, now: OffsetDateTime) -> Option<Spot> {
    let mut parts = line.split_ascii_whitespace();
    if !parts.next()?.eq_ignore_ascii_case("DX") || !parts.next()?.eq_ignore_ascii_case("de") {
        return None;
    }
    let reporter = parts.next()?.trim_end_matches(':');
    let hz = frequency(&Value::String(parts.next()?.to_owned()), 3)?;
    let call = parts.next()?;
    let mut rest: Vec<_> = parts.collect();
    let idx = rest.iter().rposition(|word| {
        word.len() == 5
            && word.ends_with('Z')
            && word
                .get(..4)
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
    })?;
    let hm = rest.remove(idx);
    let time = Time::from_hms(hm.get(..2)?.parse().ok()?, hm.get(2..4)?.parse().ok()?, 0).ok()?;
    let mut at = now.replace_time(time);
    if at > now {
        at -= time::Duration::DAY;
    }
    if (now - at).whole_seconds() >= 3600 {
        return None;
    }
    spot(
        SpotSource::DxCluster,
        call,
        hz,
        at,
        "",
        &rest.join(" "),
        reporter,
    )
}
