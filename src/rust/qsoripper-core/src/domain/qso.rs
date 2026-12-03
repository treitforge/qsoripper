//! `QsoRecord` helpers: construction, QSL status mapping, and ADIF field mapping.

use crate::proto::qsoripper::domain::{
    Band, Mode, QslStatus, QsoCompletion, QsoRecord, SyncStatus,
};
use uuid::Uuid;

/// Compare optional protobuf doubles by representation, including presence.
/// NaNs with the same representation compare equal, as in .NET protobuf.
#[must_use]
pub fn optional_double_semantically_equal(left: Option<f64>, right: Option<f64>) -> bool {
    match (left, right) {
        (Some(a), Some(b)) => a.to_bits() == b.to_bits(),
        (None, None) => true,
        _ => false,
    }
}

/// Compare complete records without treating an unchanged NaN as an edit.
///
/// Protobuf double values retain presence. Their other equality semantics
/// match the generated .NET message comparer.
#[must_use]
pub fn qso_semantically_equal(left: &QsoRecord, right: &QsoRecord) -> bool {
    let has_nan = |qso: &QsoRecord| {
        [
            qso.worked_latitude,
            qso.worked_longitude,
            qso.worked_altitude_meters,
        ]
        .into_iter()
        .flatten()
        .any(f64::is_nan)
            || qso.station_snapshot.as_ref().is_some_and(|snapshot| {
                [
                    snapshot.latitude,
                    snapshot.longitude,
                    snapshot.altitude_meters,
                ]
                .into_iter()
                .flatten()
                .any(f64::is_nan)
            })
    };
    if !optional_double_semantically_equal(left.worked_latitude, right.worked_latitude)
        || !optional_double_semantically_equal(left.worked_longitude, right.worked_longitude)
        || !optional_double_semantically_equal(
            left.worked_altitude_meters,
            right.worked_altitude_meters,
        )
    {
        return false;
    }
    if let (Some(a), Some(b)) = (&left.station_snapshot, &right.station_snapshot) {
        if !optional_double_semantically_equal(a.latitude, b.latitude)
            || !optional_double_semantically_equal(a.longitude, b.longitude)
            || !optional_double_semantically_equal(a.altitude_meters, b.altitude_meters)
        {
            return false;
        }
    }
    if left == right {
        return true;
    }
    if !has_nan(left) && !has_nan(right) {
        return false;
    }
    let mut a = left.clone();
    let mut b = right.clone();
    a.worked_latitude = None;
    b.worked_latitude = None;
    a.worked_longitude = None;
    b.worked_longitude = None;
    a.worked_altitude_meters = None;
    b.worked_altitude_meters = None;
    for snapshot in [&mut a.station_snapshot, &mut b.station_snapshot]
        .into_iter()
        .flatten()
    {
        snapshot.latitude = None;
        snapshot.longitude = None;
        snapshot.altitude_meters = None;
    }
    a == b
}

/// Map an ADIF QSL Sent/Received status character to the `QslStatus` enum.
#[must_use]
pub fn qsl_status_from_adif(s: &str) -> QslStatus {
    match s.to_uppercase().as_str() {
        "Y" => QslStatus::Yes,
        "N" => QslStatus::No,
        "R" => QslStatus::Requested,
        "Q" => QslStatus::Queued,
        "I" => QslStatus::Ignore,
        _ => QslStatus::Unspecified,
    }
}

/// Convert the `QslStatus` enum to its ADIF character representation.
#[must_use]
pub fn qsl_status_to_adif(status: QslStatus) -> Option<&'static str> {
    match status {
        QslStatus::Yes => Some("Y"),
        QslStatus::No => Some("N"),
        QslStatus::Requested => Some("R"),
        QslStatus::Queued => Some("Q"),
        QslStatus::Ignore => Some("I"),
        QslStatus::Unspecified => None,
    }
}

/// Map an ADIF `QSO_COMPLETE` value to the `QsoCompletion` enum.
#[must_use]
pub fn qso_completion_from_adif(s: &str) -> QsoCompletion {
    match s.to_uppercase().as_str() {
        "Y" => QsoCompletion::Yes,
        "N" => QsoCompletion::No,
        "NIL" => QsoCompletion::Nil,
        "?" => QsoCompletion::Uncertain,
        _ => QsoCompletion::Unspecified,
    }
}

/// Convert the `QsoCompletion` enum to its ADIF `QSO_COMPLETE` representation.
#[must_use]
pub fn qso_completion_to_adif(status: QsoCompletion) -> Option<&'static str> {
    match status {
        QsoCompletion::Yes => Some("Y"),
        QsoCompletion::No => Some("N"),
        QsoCompletion::Nil => Some("NIL"),
        QsoCompletion::Uncertain => Some("?"),
        QsoCompletion::Unspecified => None,
    }
}

/// Builder for constructing `QsoRecord` values with sensible defaults.
pub struct QsoRecordBuilder {
    record: QsoRecord,
}

impl QsoRecordBuilder {
    /// Create a builder for a QSO between the local station and the worked station.
    pub fn new(station_callsign: impl Into<String>, worked_callsign: impl Into<String>) -> Self {
        Self {
            record: QsoRecord {
                local_id: new_local_id(),
                station_callsign: station_callsign.into(),
                worked_callsign: worked_callsign.into(),
                sync_status: SyncStatus::LocalOnly.into(),
                ..Default::default()
            },
        }
    }

    #[must_use]
    /// Set the band for the QSO.
    pub fn band(mut self, band: Band) -> Self {
        self.record.band = band.into();
        self
    }

    #[must_use]
    /// Set the mode for the QSO.
    pub fn mode(mut self, mode: Mode) -> Self {
        self.record.mode = mode.into();
        self
    }

    #[must_use]
    /// Set the submode for the QSO.
    pub fn submode(mut self, submode: impl Into<String>) -> Self {
        self.record.submode = Some(submode.into());
        self
    }

    #[must_use]
    /// Set the transmit frequency in kHz (deprecated — prefer `frequency_hz`).
    #[deprecated(note = "use frequency_hz() for sub-kHz precision")]
    pub fn frequency_khz(mut self, khz: u64) -> Self {
        #[allow(deprecated)]
        {
            self.record.frequency_khz = Some(khz);
        }
        self.record.frequency_hz = Some(khz * 1000);
        self
    }

    #[must_use]
    /// Set the transmit frequency in Hz for full sub-kHz precision.
    pub fn frequency_hz(mut self, hz: u64) -> Self {
        self.record.frequency_hz = Some(hz);
        #[allow(deprecated)]
        {
            self.record.frequency_khz = Some((hz + 500) / 1000);
        }
        self
    }

    #[must_use]
    /// Set the UTC timestamp for the QSO.
    pub fn timestamp(mut self, ts: prost_types::Timestamp) -> Self {
        self.record.utc_timestamp = Some(ts);
        self
    }

    #[must_use]
    /// Set the contest identifier for the QSO.
    pub fn contest(mut self, contest_id: impl Into<String>) -> Self {
        self.record.contest_id = Some(contest_id.into());
        self
    }

    #[must_use]
    /// Set the operator comment for the QSO.
    pub fn comment(mut self, comment: impl Into<String>) -> Self {
        self.record.comment = Some(comment.into());
        self
    }

    #[must_use]
    /// Set operator notes for the QSO.
    pub fn notes(mut self, notes: impl Into<String>) -> Self {
        self.record.notes = Some(notes.into());
        self
    }

    #[must_use]
    /// Add an extra ADIF field for round-trip preservation.
    pub fn extra_field(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.record.extra_fields.insert(key.into(), value.into());
        self
    }

    #[must_use]
    /// Finalize and return the built `QsoRecord`.
    pub fn build(self) -> QsoRecord {
        self.record
    }
}

/// Generate a QSO local ID using the documented UUID format.
#[must_use]
pub fn new_local_id() -> String {
    Uuid::new_v4().to_string()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    #[test]
    fn optional_double_equality_matches_protobuf_semantics() {
        use super::optional_double_semantically_equal as equal;
        assert!(!equal(
            Some(f64::NAN),
            Some(f64::from_bits(0x7ff8_0000_0000_0001))
        ));
        assert!(equal(Some(f64::NAN), Some(f64::NAN)));
        assert!(!equal(Some(0.0), Some(-0.0)));
        assert!(!equal(Some(f64::NAN), Some(0.0)));
        assert!(!equal(Some(f64::NAN), None));
        assert!(!equal(Some(f64::INFINITY), Some(f64::NEG_INFINITY)));
    }
    use super::*;

    #[test]
    fn qsl_status_round_trips() {
        let cases = [
            ("Y", QslStatus::Yes),
            ("N", QslStatus::No),
            ("R", QslStatus::Requested),
            ("Q", QslStatus::Queued),
            ("I", QslStatus::Ignore),
        ];
        for (adif_str, expected_status) in &cases {
            let parsed = qsl_status_from_adif(adif_str);
            assert_eq!(parsed, *expected_status, "Parse mismatch for '{adif_str}'");

            let back = qsl_status_to_adif(parsed).unwrap();
            assert_eq!(back, *adif_str, "Round-trip mismatch for '{adif_str}'");
        }
    }

    #[test]
    fn qsl_status_case_insensitive() {
        assert_eq!(qsl_status_from_adif("y"), QslStatus::Yes);
        assert_eq!(qsl_status_from_adif("n"), QslStatus::No);
        assert_eq!(qsl_status_from_adif("r"), QslStatus::Requested);
    }

    #[test]
    fn qsl_status_unknown_returns_unspecified() {
        assert_eq!(qsl_status_from_adif(""), QslStatus::Unspecified);
        assert_eq!(qsl_status_from_adif("X"), QslStatus::Unspecified);
        assert_eq!(qsl_status_to_adif(QslStatus::Unspecified), None);
    }

    #[test]
    fn builder_creates_valid_record() {
        let record = QsoRecordBuilder::new("AA7BQ", "VK9NS")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .frequency_hz(14_074_000)
            .comment("Great signal".to_string())
            .build();

        assert_eq!(record.station_callsign, "AA7BQ");
        assert_eq!(record.worked_callsign, "VK9NS");
        assert_eq!(record.band, Band::Band20m as i32);
        assert_eq!(record.mode, Mode::Ft8 as i32);
        assert_eq!(record.frequency_hz, Some(14_074_000));
        #[allow(deprecated)]
        {
            assert_eq!(record.frequency_khz, Some(14_074));
        }
        assert_eq!(record.comment.as_deref(), Some("Great signal"));
        assert_eq!(record.sync_status, SyncStatus::LocalOnly as i32);
        assert!(!record.local_id.is_empty());
    }

    #[test]
    fn builder_extra_fields_preserved() {
        let record = QsoRecordBuilder::new("AA7BQ", "VK9NS")
            .extra_field("MY_RIG", "Icom IC-7300")
            .extra_field("ANT_AZ", "270")
            .build();

        assert_eq!(
            record.extra_fields.get("MY_RIG").map(String::as_str),
            Some("Icom IC-7300")
        );
        assert_eq!(
            record.extra_fields.get("ANT_AZ").map(String::as_str),
            Some("270")
        );
        assert_eq!(record.extra_fields.len(), 2);
    }

    #[test]
    fn builder_generates_unique_local_ids() {
        let first = QsoRecordBuilder::new("AA7BQ", "VK9NS").build();
        let second = QsoRecordBuilder::new("AA7BQ", "VK9NS").build();

        assert_ne!(first.local_id, second.local_id);
        assert!(Uuid::parse_str(&first.local_id).is_ok());
        assert!(Uuid::parse_str(&second.local_id).is_ok());
    }

    #[test]
    fn builder_submode_set() {
        let record = QsoRecordBuilder::new("AA7BQ", "VK9NS")
            .mode(Mode::Ssb)
            .submode("USB")
            .build();

        assert_eq!(record.mode, Mode::Ssb as i32);
        assert_eq!(record.submode.as_deref(), Some("USB"));
    }

    #[test]
    fn default_qso_record_has_expected_defaults() {
        let record = QsoRecord::default();
        assert_eq!(record.band, Band::Unspecified as i32);
        assert_eq!(record.mode, Mode::Unspecified as i32);
        assert_eq!(record.sync_status, SyncStatus::LocalOnly as i32);
        assert_eq!(record.qsl_sent_status, QslStatus::Unspecified as i32);
        assert_eq!(record.qsl_received_status, QslStatus::Unspecified as i32);
        assert!(record.extra_fields.is_empty());
    }

    #[test]
    fn qso_record_prost_serialization_round_trip() {
        use prost::Message;

        let record = QsoRecordBuilder::new("W1AW", "JA1ABC")
            .band(Band::Band40m)
            .mode(Mode::Cw)
            .frequency_hz(7_030_000)
            .comment("CW contest")
            .extra_field("CHECK", "73")
            .build();

        // Serialize
        let mut buf = Vec::new();
        record.encode(&mut buf).expect("encode failed");
        assert!(!buf.is_empty());

        // Deserialize
        let decoded = QsoRecord::decode(buf.as_slice()).expect("decode failed");
        assert_eq!(decoded.station_callsign, "W1AW");
        assert_eq!(decoded.worked_callsign, "JA1ABC");
        assert_eq!(decoded.band, Band::Band40m as i32);
        assert_eq!(decoded.mode, Mode::Cw as i32);
        assert_eq!(decoded.frequency_hz, Some(7_030_000));
        #[allow(deprecated)]
        {
            assert_eq!(decoded.frequency_khz, Some(7_030));
        }
        assert_eq!(decoded.comment.as_deref(), Some("CW contest"));
        assert_eq!(
            decoded.extra_fields.get("CHECK").map(String::as_str),
            Some("73")
        );
    }
}
