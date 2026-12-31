//! Strict ADIF framing for the `LoTW` report endpoint.

use super::{LotwError, LotwReport};
use crate::adif::AdifMapper;
use crate::proto::qsoripper::domain::QsoRecord;
use difa::{Record, Tag, TagDecoder};
use futures::StreamExt;
use time::PrimitiveDateTime;

fn invalid_report() -> LotwError {
    LotwError::Adif("Incomplete or invalid confirmation report.".into())
}

pub(super) fn valid_watermark(value: &str) -> bool {
    PrimitiveDateTime::parse(
        value,
        time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
    )
    .is_ok()
}

impl LotwReport {
    pub(super) async fn parse(data: &[u8]) -> Result<Self, LotwError> {
        // The import reader can ignore a partial tail. A sync cannot advance past it.
        let mut tags = TagDecoder::new_stream(data, false);
        let mut current = Record::new();
        let mut expected = None;
        let mut report = Self::default();
        while let Some(tag) = tags.next().await {
            match tag.map_err(|_| invalid_report())? {
                Tag::Field(field) => current
                    .insert(field.name(), field.value().clone())
                    .map_err(|_| invalid_report())?,
                Tag::Eoh if expected.is_none() => {
                    let count = current.get("APP_LOTW_NUMREC").ok_or_else(invalid_report)?;
                    expected = Some(
                        count
                            .as_str()
                            .trim()
                            .parse::<usize>()
                            .map_err(|_| invalid_report())?,
                    );
                    if let Some(value) = current.get("APP_LOTW_LASTQSL") {
                        let value = value.as_str();
                        let watermark = value.trim();
                        if !valid_watermark(watermark) {
                            return Err(invalid_report());
                        }
                        report.high_water = Some(watermark.to_owned());
                    }
                    current = Record::new();
                }
                Tag::Eor if expected.is_some() => {
                    report.confirmations.push(map_record(current)?);
                    current = Record::new();
                }
                _ => return Err(invalid_report()),
            }
        }
        if expected != Some(report.confirmations.len()) || current.fields().next().is_some() {
            return Err(invalid_report());
        }
        Ok(report)
    }
}

fn map_record(mut record: Record) -> Result<QsoRecord, LotwError> {
    if record.get("MODE").is_none() {
        if let Some(value) = record.get("APP_LOTW_MODE").cloned() {
            record.insert("MODE", value).map_err(|_| invalid_report())?;
        }
    }
    for field in ["CALL", "QSO_DATE", "TIME_ON", "BAND", "MODE"] {
        if record
            .get(field)
            .is_none_or(|value| value.as_str().trim().is_empty())
        {
            return Err(invalid_report());
        }
    }
    let mut qso = AdifMapper::record_to_qso(&record);
    // Normal file imports can infer a station from OPERATOR. Reports must identify it.
    if record.get("STATION_CALLSIGN").is_none() {
        qso.station_callsign.clear();
    }
    if qso.utc_timestamp.is_none()
        || (record.get("QSL_RCVD").is_some()
            && qso.qsl_received_status != super::QslStatus::Yes as i32)
        || (record.get("LOTW_QSL_RCVD").is_some()
            && qso.lotw_received_status != super::QslStatus::Yes as i32)
        || (record.get("QSLRDATE").is_some() && qso.qsl_received_date.is_none())
        || (record.get("LOTW_QSLRDATE").is_some() && qso.lotw_received_date.is_none())
    {
        return Err(invalid_report());
    }
    Ok(qso)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::LotwReport;
    use crate::proto::qsoripper::domain::{Mode, QslStatus};

    #[tokio::test]
    async fn parses_standard_and_legacy_confirmations_without_using_the_operator() {
        let fixture = include_str!("../../../../../tests/fixtures/lotw_confirmations.adi");
        let legacy = LotwReport::parse(fixture.as_bytes()).await.expect("legacy");
        for invalid in [
            fixture.replace("20260809", "20260231"),
            fixture.replace("<EOR>", "<QSL_RCVD:1>X<EOR>"),
        ] {
            assert!(LotwReport::parse(invalid.as_bytes()).await.is_err());
        }
        assert_eq!(legacy.high_water.as_deref(), Some("2026-08-09 12:34:56"));
        assert_eq!(
            legacy
                .confirmations
                .first()
                .expect("legacy record")
                .lotw_received,
            Some(true)
        );
        let standard = fixture
            .replace("LOTW_QSL", "QSL")
            .replace("<MODE:3>", "<APP_LoTW_MODE:3>")
            .replace(
                "<STATION_CALLSIGN:6>KC7AVA",
                "<OPERATOR:4>W1AW<APP_LoTW_OWNCALL:6>KC7AVA",
            );
        let report = LotwReport::parse(standard.as_bytes())
            .await
            .expect("standard");
        let qso = report.confirmations.first().expect("report record");
        assert_eq!(qso.mode, Mode::Ft8 as i32);
        assert_eq!(qso.qsl_received_status, QslStatus::Yes as i32);
        assert_eq!(
            qso.extra_fields.get("APP_LOTW_OWNCALL").map(String::as_str),
            Some("KC7AVA")
        );
        assert!(qso.station_callsign.is_empty());
        assert!(LotwReport::parse(b"<APP_LOTW_NUMREC:1>0<EOH>")
            .await
            .expect("empty")
            .confirmations
            .is_empty());
    }

    #[tokio::test]
    async fn rejects_incomplete_or_malformed_reports_without_echoing_input() {
        for value in [
            "Service unavailable",
            "<EOH>",
            "<APP_LOTW_NUMREC:1>1<EOH>",
            "<APP_LOTW_NUMREC:1>0<EOH><CALL:4>W1AW",
            "<APP_LOTW_NUMREC:1>0<EOH><CALL:4>W1AW<EOR>",
            "<APP_LOTW_NUMREC:1>z<EOH>",
            "<APP_LOTW_LASTQSL:19>2026-02-31 21:00:00<APP_LOTW_NUMREC:1>0<EOH>",
            "<APP_LOTW_NUMREC:1>0<EOH><EOH>",
            "<APP_LOTW_NUMREC:1>1<EOH><QSL_RCVD:1>Y<QSL_RCVD:1>N<EOR>",
        ] {
            let error = LotwReport::parse(value.as_bytes())
                .await
                .expect_err("bad report");
            assert!(!error.to_string().contains(value));
        }
    }
}
