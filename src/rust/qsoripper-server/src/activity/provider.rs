//! Adapters for the official park and summit CSV formats.

use csv::StringRecord;
use qsoripper_core::domain::activity::{valid_pota, valid_sota};
use qsoripper_core::geodesy::{maidenhead_to_geopoint, validate_point};
use qsoripper_core::proto::qsoripper::domain::{
    ActivityCatalogSnapshot, ActivityLocation, ActivityProgram, GeoPoint,
};
use sha2::{Digest, Sha256};
use time::{macros::format_description, Date, OffsetDateTime};

pub(super) const INVALID: &str = "The catalog has an invalid format or no active locations.";
pub(super) const MAX_ROWS: usize = 300_000;

pub(super) fn valid_reference(program: ActivityProgram, value: &str) -> bool {
    match program {
        ActivityProgram::Pota => valid_pota(value),
        ActivityProgram::Sota => valid_sota(value),
        ActivityProgram::Unspecified => false,
    }
}

fn day(text: &str) -> Result<Date, &'static str> {
    Date::parse(text, format_description!("[day]/[month]/[year]")).map_err(|_| INVALID)
}

fn point(lat: &str, lon: &str) -> Option<GeoPoint> {
    let coordinates = GeoPoint {
        latitude: lat.parse().ok()?,
        longitude: lon.parse().ok()?,
    };
    validate_point(&coordinates).ok()?;
    Some(coordinates)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "validated degrees map to 4320 nonnegative subsquares per axis"
)]
fn grid(point: &GeoPoint) -> String {
    // The upper edge belongs to the last valid cell.
    let x = (((point.longitude + 180.0) * 12.0) as u32).min(4319);
    let y = (((point.latitude + 90.0) * 24.0) as u32).min(4319);
    [
        65 + x / 240,
        65 + y / 240,
        48 + x / 24 % 10,
        48 + y / 24 % 10,
        65 + x % 24,
        65 + y % 24,
    ]
    .into_iter()
    .filter_map(char::from_u32)
    .collect()
}

fn read_location(
    program: ActivityProgram,
    headers: &StringRecord,
    row: &StringRecord,
    today: Date,
) -> Result<Option<ActivityLocation>, &'static str> {
    let get = |key: &str| {
        headers
            .iter()
            .position(|h| h == key)
            .and_then(|i| row.get(i))
            .map(str::trim)
            .ok_or(INVALID)
    };
    let mut site = ActivityLocation {
        program: program.into(),
        ..Default::default()
    };
    match program {
        ActivityProgram::Pota => {
            if get("active")? != "1" {
                return Ok(None);
            }
            site.reference = get("reference")?.to_ascii_uppercase();
            get("name")?.clone_into(&mut site.display_name);
            get("locationDesc")?.clone_into(&mut site.region);
            site.coordinates = point(get("latitude")?, get("longitude")?);
            let supplied = get("grid")?;
            if supplied.is_ascii() && maidenhead_to_geopoint(supplied).is_ok() {
                site.grid = supplied.to_ascii_uppercase();
            }
        }
        ActivityProgram::Sota => {
            if today < day(get("ValidFrom")?)? || today > day(get("ValidTo")?)? {
                return Ok(None);
            }
            site.reference = get("SummitCode")?.to_ascii_uppercase();
            get("SummitName")?.clone_into(&mut site.display_name);
            get("RegionName")?.clone_into(&mut site.region);
            get("AssociationName")?.clone_into(&mut site.association);
            site.coordinates = point(get("Latitude")?, get("Longitude")?);
            site.altitude_meters = get("AltM")?.parse::<f64>().ok().filter(|n| n.is_finite());
        }
        ActivityProgram::Unspecified => return Err(INVALID),
    }
    if !valid_reference(program, &site.reference) || site.display_name.is_empty() {
        return Ok(None);
    }
    if site.grid.is_empty() {
        if let Some(p) = &site.coordinates {
            site.grid = grid(p);
        }
    }
    Ok(Some(site))
}

pub(super) fn parse(
    program: ActivityProgram,
    source: String,
    bytes: &[u8],
    now: OffsetDateTime,
) -> Result<ActivityCatalogSnapshot, &'static str> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| INVALID)?
        .trim_start_matches('\u{feff}');
    let text = if program == ActivityProgram::Sota && text.starts_with("SOTA Summits List") {
        text.split_once('\n').ok_or(INVALID)?.1
    } else {
        text
    };
    // Both feeds use one physical line per record. Bound malformed quoted rows before CSV parsing.
    for (i, line) in text.lines().enumerate() {
        if i > MAX_ROWS
            || line.len() > 4096
            || line.matches('"').count() % 2 != 0
            || line.matches(',').count() > 128
            || line.chars().any(|c| c.is_control() && c != '\t')
        {
            return Err(INVALID);
        }
    }
    let sanitized = text.contains('\t').then(|| text.replace('\t', " "));
    let mut csv = csv::Reader::from_reader(sanitized.as_deref().unwrap_or(text).as_bytes());
    let headers = csv.headers().map_err(|_| INVALID)?.clone();
    let mut locations = Vec::new();
    let mut row = StringRecord::new();
    while csv.read_record(&mut row).map_err(|_| INVALID)? {
        if let Some(site) = read_location(program, &headers, &row, now.date())? {
            locations.push(site);
        }
    }
    if locations.is_empty() {
        return Err(INVALID);
    }
    locations.sort_by(|a, b| a.reference.cmp(&b.reference));
    locations.dedup_by(|a, b| a.reference == b.reference);
    Ok(ActivityCatalogSnapshot {
        program: program.into(),
        source,
        source_version: format!("{:x}", Sha256::digest(bytes)),
        refreshed_at: Some(qsoripper_core::utc::to_timestamp(now)),
        locations,
    })
}
