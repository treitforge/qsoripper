//! Consistency checks shared by interactive clients and engine writes.

use crate::proto::qsoripper::domain::{Band, QsoRecord, RstReport};
use crate::rig_control::band_mapping::frequency_hz_to_band;
use prost_types::Timestamp;

#[derive(Clone, Copy, PartialEq)]
struct OperatingSide {
    band: i32,
    hz: Option<u64>,
    khz: Option<u64>,
}

impl OperatingSide {
    fn validate(self, receive: bool) -> Result<(), String> {
        let prefix = if receive { "frequency_rx" } else { "frequency" };
        let band = Band::try_from(self.band).map_err(|_| {
            if receive {
                "band_rx is invalid."
            } else {
                "band is invalid."
            }
            .to_owned()
        })?;
        let (hz, unit) = if let Some(hz) = self.hz {
            (hz, "hz")
        } else if let Some(khz) = self.khz {
            (
                khz.checked_mul(1000)
                    .ok_or_else(|| format!("{prefix}_khz is too large."))?,
                "khz",
            )
        } else {
            return Ok(());
        };
        if hz == 0 {
            return Err(format!("{prefix}_{unit} must be positive."));
        }
        let mapped = frequency_hz_to_band(hz);
        if band != Band::Unspecified && mapped != Band::Unspecified && mapped != band {
            let field = if receive { "band_rx" } else { "band" };
            return Err(format!("{prefix}_{unit} does not match {field}."));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
struct ReportFields {
    readability: Option<u32>,
    strength: Option<u32>,
    tone: Option<u32>,
}

impl From<Option<&RstReport>> for ReportFields {
    fn from(report: Option<&RstReport>) -> Self {
        Self {
            readability: report.and_then(|r| r.readability),
            strength: report.and_then(|r| r.strength),
            tone: report.and_then(|r| r.tone),
        }
    }
}

impl ReportFields {
    fn validate(self, name: &str, previous: Self) -> Result<(), String> {
        for (field, value, old_value, max) in [
            ("readability", self.readability, previous.readability, 5),
            ("strength", self.strength, previous.strength, 9),
            ("tone", self.tone, previous.tone, 9),
        ] {
            if value != old_value && value.is_some_and(|v| v == 0 || v > max) {
                return Err(format!("{name}.{field} must be between 1 and {max}."));
            }
        }
        Ok(())
    }
}

/// Snapshot of the validated values so a client can edit a record in place.
#[derive(Clone, Copy)]
pub struct ContactFields {
    start: Option<Timestamp>,
    end: Option<Timestamp>,
    tx: OperatingSide,
    rx: OperatingSide,
    sent: ReportFields,
    received: ReportFields,
}

impl From<&QsoRecord> for ContactFields {
    #[allow(deprecated)]
    fn from(qso: &QsoRecord) -> Self {
        Self {
            start: qso.utc_timestamp,
            end: qso.utc_end_timestamp,
            sent: qso.rst_sent.as_ref().into(),
            received: qso.rst_received.as_ref().into(),
            tx: OperatingSide {
                band: qso.band,
                hz: qso.frequency_hz,
                khz: qso.frequency_khz,
            },
            rx: OperatingSide {
                band: qso.band_rx,
                hz: qso.frequency_rx_hz,
                khz: qso.frequency_rx_khz,
            },
        }
    }
}

impl ContactFields {
    /// Check each changed group independently so unrelated legacy data survives edits.
    ///
    /// # Errors
    /// Returns the name of an inconsistent field and how it failed validation.
    pub fn validate(&self, previous: Option<&Self>) -> Result<(), String> {
        if previous.is_none_or(|p| self.start != p.start || self.end != p.end) {
            if let (Some(start), Some(end)) = (self.start, self.end) {
                if (end.seconds, end.nanos) < (start.seconds, start.nanos) {
                    return Err("utc_end_timestamp must not precede utc_timestamp.".into());
                }
            }
        }
        if previous.is_none_or(|p| self.tx != p.tx) {
            self.tx.validate(false)?;
        }
        if previous.is_none_or(|p| self.rx != p.rx) {
            self.rx.validate(true)?;
        }
        self.sent
            .validate("rst_sent", previous.map(|p| p.sent).unwrap_or_default())?;
        self.received.validate(
            "rst_received",
            previous.map(|p| p.received).unwrap_or_default(),
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(deprecated)]
    fn exact_hz_takes_precedence_and_unknown_frequencies_are_allowed() {
        let mut qso = QsoRecord {
            band: Band::Band20m as i32,
            frequency_hz: Some(14_074_123),
            frequency_khz: Some(7_100),
            frequency_rx_hz: Some(435_000_000),
            frequency_rx_khz: Some(u64::MAX),
            ..Default::default()
        };
        assert!(ContactFields::from(&qso).validate(None).is_ok());
        qso.frequency_hz = Some(15_000_000);
        assert!(ContactFields::from(&qso).validate(None).is_ok());
        qso.frequency_hz = Some(0);
        assert!(ContactFields::from(&qso)
            .validate(None)
            .is_err_and(|e| e.contains("frequency_hz")));
        qso.frequency_hz = Some(14_000_000);
        qso.frequency_rx_hz = None;
        assert!(ContactFields::from(&qso)
            .validate(None)
            .is_err_and(|e| e.contains("frequency_rx_khz")));
        qso.frequency_rx_khz = None;
        qso.band_rx = 99999;
        assert!(ContactFields::from(&qso)
            .validate(None)
            .is_err_and(|e| e.contains("band_rx")));
    }
}
