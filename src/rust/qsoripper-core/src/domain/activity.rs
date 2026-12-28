//! ADIF portable activity references. A reference is independent of catalog freshness.

use crate::proto::qsoripper::domain::QsoRecord;
use std::collections::HashSet;

fn token(value: &str, max: usize) -> bool {
    (1..=max).contains(&value.len()) && value.bytes().all(|c| c.is_ascii_alphanumeric())
}

fn digits(value: &str, min: usize) -> bool {
    (min..=5).contains(&value.len()) && value.bytes().all(|c| c.is_ascii_digit())
}

/// Check an ADIF `POTARef`, including a possible ISO 3166-2 location.
#[must_use]
pub fn valid_pota(value: &str) -> bool {
    let reference = if let Some((base, region)) = value.split_once('@') {
        let Some((country, subdivision)) = region.split_once('-') else {
            return false;
        };
        if country.len() != 2
            || !country.bytes().all(|c| c.is_ascii_alphabetic())
            || !token(subdivision, 3)
        {
            return false;
        }
        base
    } else {
        value
    };
    reference
        .split_once('-')
        .is_some_and(|(program, number)| token(program, 4) && digits(number, 4))
}

/// Check an association/region-number summit code without consulting the catalog.
#[must_use]
pub fn valid_sota(value: &str) -> bool {
    value.split_once('/').is_some_and(|(association, code)| {
        token(association, 6)
            && code
                .split_once('-')
                .is_some_and(|(region, number)| token(region, 5) && digits(number, 3))
    })
}

fn canonical(value: &str) -> String {
    value.trim_ascii().to_ascii_uppercase()
}

fn normalize_parks(parks: &mut Vec<String>) {
    let mut seen = HashSet::new();
    let single = parks.len() == 1;
    parks.retain_mut(|park| {
        if park.len() == park.trim_ascii().len() {
            park.make_ascii_uppercase();
        } else {
            *park = canonical(park);
        }
        single || seen.insert(park.clone())
    });
}

fn promote_parks(value: &str, parks: &mut Vec<String>) -> bool {
    if parks.is_empty() {
        // A partial promotion would hide the malformed part on export.
        if !value.split(',').all(|item| valid_pota(item.trim_ascii())) {
            return false;
        }
        parks.extend(value.split(',').map(canonical));
    }
    true
}

fn promote_summit(value: &str, summit: &mut Option<String>) -> bool {
    if summit.is_none() {
        if !valid_sota(value.trim_ascii()) {
            return false;
        }
        *summit = Some(canonical(value));
    }
    true
}

/// Upgrade legacy fields without changing unrelated overflow data or import identity.
pub fn normalize(qso: &mut QsoRecord) {
    qso.extra_fields.retain(|key, value| {
        if key.eq_ignore_ascii_case("MY_POTA_REF") {
            !promote_parks(value, &mut qso.my_pota_refs)
        } else if key.eq_ignore_ascii_case("POTA_REF") {
            !promote_parks(value, &mut qso.pota_refs)
        } else if key.eq_ignore_ascii_case("MY_SOTA_REF") {
            !promote_summit(value, &mut qso.my_sota_ref)
        } else if key.eq_ignore_ascii_case("SOTA_REF") {
            !promote_summit(value, &mut qso.sota_ref)
        } else {
            true
        }
    });
    normalize_parks(&mut qso.my_pota_refs);
    normalize_parks(&mut qso.pota_refs);
    for summit in [&mut qso.my_sota_ref, &mut qso.sota_ref]
        .into_iter()
        .flatten()
    {
        *summit = canonical(summit);
    }
}

/// Return a field-specific error for an invalid dedicated API value.
#[must_use]
pub fn validation_error(qso: &QsoRecord) -> Option<&'static str> {
    if !qso.my_pota_refs.iter().all(|p| valid_pota(p)) {
        Some("my_pota_refs contains an invalid park reference.")
    } else if !qso.pota_refs.iter().all(|p| valid_pota(p)) {
        Some("pota_refs contains an invalid park reference.")
    } else if qso.my_sota_ref.as_deref().is_some_and(|s| !valid_sota(s)) {
        Some("my_sota_ref is invalid.")
    } else if qso.sota_ref.as_deref().is_some_and(|s| !valid_sota(s)) {
        Some("sota_ref is invalid.")
    } else {
        None
    }
}

/// Ignore stale overflow values when serializing an unnormalized request.
#[must_use]
pub fn overrides(qso: &QsoRecord, key: &str) -> bool {
    (!qso.my_pota_refs.is_empty() && key.eq_ignore_ascii_case("MY_POTA_REF"))
        || (!qso.pota_refs.is_empty() && key.eq_ignore_ascii_case("POTA_REF"))
        || (qso.my_sota_ref.is_some() && key.eq_ignore_ascii_case("MY_SOTA_REF"))
        || (qso.sota_ref.is_some() && key.eq_ignore_ascii_case("SOTA_REF"))
}
