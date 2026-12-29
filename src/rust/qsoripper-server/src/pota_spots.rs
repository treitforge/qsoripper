use qsoripper_core::{
    domain::activity::valid_pota,
    proto::qsoripper::services::{
        pota_spot_service_server::PotaSpotService, MatchPotaSpotRequest, MatchPotaSpotResponse,
    },
};
use serde_json::Value;
use std::{collections::BTreeSet, time::Duration};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tonic::{Request, Response, Status};

pub(crate) struct Spots;

fn unavailable() -> Status {
    Status::unavailable("POTA spots unavailable")
}

#[tonic::async_trait]
impl PotaSpotService for Spots {
    async fn match_pota_spot(
        &self,
        request: Request<MatchPotaSpotRequest>,
    ) -> Result<Response<MatchPotaSpotResponse>, Status> {
        if std::env::var("QSORIPPER_POTA_SPOTS_ENABLED").as_deref() != Ok("1") {
            return Err(Status::failed_precondition("POTA spots disabled"));
        }
        let query = request.into_inner();
        if query.callsign.trim().is_empty()
            || query.mode.trim().is_empty()
            || query.frequency_hz == 0
        {
            return Err(Status::invalid_argument(
                "Specify callsign, frequency and mode",
            ));
        }
        let mut response = reqwest::Client::builder()
            .timeout(Duration::from_secs(4))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| unavailable())?
            .get("https://api.pota.app/spot/activator")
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
        let rows: Vec<Value> = serde_json::from_slice(&data).map_err(|_| unavailable())?;
        let references = matches(&rows, &query, OffsetDateTime::now_utc());
        Ok(Response::new(MatchPotaSpotResponse { references }))
    }
}

fn park(row: &Value, query: &MatchPotaSpotRequest, now: OffsetDateTime) -> Option<String> {
    let text = |key: &str| row.get(key)?.as_str().map(str::trim);
    if !text("activator")?.eq_ignore_ascii_case(query.callsign.trim())
        || !text("mode")?.eq_ignore_ascii_case(query.mode.trim())
    {
        return None;
    }
    let freq = row.get("frequency")?;
    let khz = freq
        .as_str()
        .map_or_else(|| freq.to_string(), |s| s.trim().to_owned());
    let (whole, fraction) = khz.split_once('.').unwrap_or((&khz, ""));
    let fraction = fraction.trim_end_matches('0');
    if fraction.len() > 3 || !khz.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
        return None;
    }
    let hz = whole
        .parse::<u64>()
        .ok()?
        .checked_mul(1000)?
        .checked_add(format!("{fraction:0<3}").parse().ok()?)?;
    if hz != query.frequency_hz {
        return None;
    }
    let stamp = text("spotTime")?;
    let at = OffsetDateTime::parse(stamp, &Rfc3339)
        .or_else(|_| OffsetDateTime::parse(&format!("{stamp}Z"), &Rfc3339))
        .ok()?;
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
