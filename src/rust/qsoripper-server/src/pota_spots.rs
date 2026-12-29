use qsoripper_core::{
    domain::activity::{valid_pota, valid_sota},
    proto::qsoripper::services::{
        pota_spot_service_server::PotaSpotService, sota_spot_service_server::SotaSpotService,
        MatchPotaSpotRequest, MatchPotaSpotResponse, MatchSotaSpotRequest, MatchSotaSpotResponse,
    },
};
use serde_json::Value;
use std::{collections::BTreeSet, time::Duration};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tonic::{Request, Response, Status};

pub(crate) struct Spots;

fn unavailable() -> Status {
    Status::unavailable("Spot feed unavailable")
}

#[tonic::async_trait]
impl PotaSpotService for Spots {
    async fn match_pota_spot(
        &self,
        request: Request<MatchPotaSpotRequest>,
    ) -> Result<Response<MatchPotaSpotResponse>, Status> {
        let query = request.into_inner();
        let rows = feed(
            "POTA",
            "https://api.pota.app/spot/activator",
            &query.callsign,
            &query.mode,
            query.frequency_hz,
        )
        .await?;
        let references = matches(&rows, &query, OffsetDateTime::now_utc());
        Ok(Response::new(MatchPotaSpotResponse { references }))
    }
}

#[tonic::async_trait]
impl SotaSpotService for Spots {
    async fn match_sota_spot(
        &self,
        request: Request<MatchSotaSpotRequest>,
    ) -> Result<Response<MatchSotaSpotResponse>, Status> {
        let query = request.into_inner();
        let rows = feed(
            "SOTA",
            "https://api2.sota.org.uk/api/spots/100/all/all",
            &query.callsign,
            &query.mode,
            query.frequency_hz,
        )
        .await?;
        Ok(Response::new(MatchSotaSpotResponse {
            references: summits(&rows, &query, OffsetDateTime::now_utc()),
        }))
    }
}

async fn feed(
    program: &str,
    url: &str,
    call: &str,
    mode: &str,
    hz: u64,
) -> Result<Vec<Value>, Status> {
    if std::env::var(format!("QSORIPPER_{program}_SPOTS_ENABLED")).as_deref() != Ok("1") {
        return Err(Status::failed_precondition("Spots disabled"));
    }
    if call.trim().is_empty() || mode.trim().is_empty() || hz == 0 {
        return Err(Status::invalid_argument(
            "Specify callsign, frequency and mode",
        ));
    }
    if let Some(path) = std::env::var_os(format!("QSORIPPER_{program}_SPOTS_FILE")) {
        return tokio::task::spawn_blocking(move || {
            use std::io::Read;
            let mut bytes = Vec::new();
            std::fs::File::open(path)?
                .take(4_194_305)
                .read_to_end(&mut bytes)?;
            Ok::<_, std::io::Error>(bytes)
        })
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())
        .and_then(|bytes| {
            if bytes.len() > 4_194_304 {
                return Err(unavailable());
            }
            serde_json::from_slice(&bytes).map_err(|_| unavailable())
        });
    }
    let mut response = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| unavailable())?
        .get(url)
        .send()
        .await
        .map_err(|_| unavailable())?;
    if !response.status().is_success() {
        return Err(unavailable());
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
        if data.len() + chunk.len() > 4_194_304 {
            return Err(unavailable());
        }
        data.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&data).map_err(|_| unavailable())
}

fn stamp(value: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(value, &Rfc3339)
        .or_else(|_| OffsetDateTime::parse(&format!("{value}Z"), &Rfc3339))
        .ok()
}

fn frequency(freq: &Value, places: u32) -> Option<u64> {
    let number = freq
        .as_str()
        .map_or_else(|| freq.to_string(), |s| s.trim().to_owned());
    let (whole, fraction) = number.split_once('.').unwrap_or((&number, ""));
    let fraction = fraction.trim_end_matches('0');
    let digits = u32::try_from(fraction.len()).ok()?;
    if digits > places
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

fn summits(rows: &[Value], query: &MatchSotaSpotRequest, now: OffsetDateTime) -> Vec<String> {
    let mut newest = std::collections::BTreeMap::<String, OffsetDateTime>::new();
    let mut stops = std::collections::BTreeMap::<String, OffsetDateTime>::new();
    for row in rows {
        let text = |key: &str| {
            row.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
        };
        let site = text("summitCode").to_ascii_uppercase();
        if !text("activatorCallsign").eq_ignore_ascii_case(query.callsign.trim())
            || !valid_sota(&site)
        {
            continue;
        }
        let Some(at) = stamp(text("timeStamp")) else {
            continue;
        };
        if !(0..900).contains(&(now - at).whole_seconds()) || at > now {
            continue;
        }
        // A QRT row often has no frequency or mode. It cancels earlier spots on this summit.
        let target = if text("type").eq_ignore_ascii_case("QRT") {
            &mut stops
        } else if text("mode").eq_ignore_ascii_case(query.mode.trim())
            && row.get("frequency").and_then(|f| frequency(f, 6)) == Some(query.frequency_hz)
        {
            &mut newest
        } else {
            continue;
        };
        let last = target.entry(site).or_insert(at);
        *last = (*last).max(at);
    }
    newest.retain(|site, at| stops.get(site).is_none_or(|end| *end < *at));
    newest.into_keys().collect()
}

fn park(row: &Value, query: &MatchPotaSpotRequest, now: OffsetDateTime) -> Option<String> {
    let text = |key: &str| row.get(key)?.as_str().map(str::trim);
    if !text("activator")?.eq_ignore_ascii_case(query.callsign.trim())
        || !text("mode")?.eq_ignore_ascii_case(query.mode.trim())
    {
        return None;
    }
    if frequency(row.get("frequency")?, 3)? != query.frequency_hz {
        return None;
    }
    let at = stamp(text("spotTime")?)?;
    let age = now - at;
    if age.is_negative()
        || age.whole_seconds() >= 900
        || row.get("expire").map_or(Some(1), Value::as_i64)? <= 0
        || !matches!(
            row.get("invalid"),
            None | Some(Value::Null | Value::Bool(false))
        )
    {
        return None;
    }
    let reference = text("reference")?.to_ascii_uppercase();
    valid_pota(&reference).then_some(reference)
}

fn matches(rows: &[Value], query: &MatchPotaSpotRequest, now: OffsetDateTime) -> Vec<String> {
    let mut parks = BTreeSet::new();
    for row in rows {
        if let Some(primary) = park(row, query, now) {
            parks.insert(primary);
            if let Some(others) = row.get("otherReferences").and_then(Value::as_str) {
                parks.extend(
                    others
                        .split(',')
                        .map(|s| s.trim().to_ascii_uppercase())
                        .filter(|s| valid_pota(s)),
                );
            }
        }
    }
    parks.into_iter().collect()
}

#[test]
fn exact_current_spots_only() {
    use serde_json::json;
    let query = MatchPotaSpotRequest {
        callsign: "iw9ffi".into(),
        frequency_hz: 14_250_000,
        mode: "SSB".into(),
    };
    let now = time::macros::datetime!(2026-12-29 04:00 UTC);
    let row = json!({"activator":"IW9FFI","frequency":"14250.0","mode":"SSB","spotTime":"2026-12-29T03:59:00","reference":"IT-1128"});
    for (key, value) in [
        ("frequency", json!(14_250_000)),
        ("mode", json!("CW")),
        ("activator", json!("IW9FFI/P")),
        ("expire", json!(0)),
        ("invalid", json!(true)),
        ("spotTime", json!("2026-12-29T03:45:00Z")),
        ("reference", json!("bad")),
    ] {
        let mut other = row.clone();
        if let Some(fields) = other.as_object_mut() {
            fields.insert(key.into(), value);
        }
        assert_eq!(park(&other, &query, now), None);
    }
    let mut other = row.clone();
    if let Some(fields) = other.as_object_mut() {
        fields.insert("otherReferences".into(), json!("IT-1129"));
    }
    assert_eq!(
        matches(&[row.clone(), row, other], &query, now),
        ["IT-1128", "IT-1129"]
    );
}

#[test]
fn summit_qrt_and_exact_hz() {
    use serde_json::json;
    let now = time::macros::datetime!(2026-12-29 04:00 UTC);
    let query = MatchSotaSpotRequest {
        callsign: "K7TST/P".into(),
        frequency_hz: 14_062_500,
        mode: "CW".into(),
    };
    let row = json!({"activatorCallsign":"k7tst/p","summitCode":"W7O/CC-001","timeStamp":"2026-12-29T03:59:00.661504Z","frequency":14.0625,"mode":"cw"});
    let stop = json!({"activatorCallsign":"K7TST/P","summitCode":"W7O/CC-001","timeStamp":"2026-12-29T03:59:01Z","type":"QRT"});
    assert_eq!(
        summits(std::slice::from_ref(&row), &query, now),
        ["W7O/CC-001"]
    );
    assert!(summits(&[stop, row], &query, now).is_empty());
}
