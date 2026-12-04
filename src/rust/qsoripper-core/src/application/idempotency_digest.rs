//! Canonical digest for an idempotent QSO creation request.

use crate::proto::qsoripper::domain::QsoRecord;
use prost::Message;
use sha2::{Digest, Sha256};

const PREFIX: &[u8] = b"qsoripper-log-once-v1\0";

/// Return the version-one digest of the exact submitted QSO and sync flags.
///
/// # Errors
/// Returns an error if the protobuf wire data cannot be canonicalized.
pub fn canonical_log_qso_digest(
    qso: &QsoRecord,
    sync_to_qrz: bool,
    sync_to_lotw: bool,
) -> Result<[u8; 32], &'static str> {
    let mut without_map = qso.clone();
    without_map.extra_fields.clear();
    let mut fields = split_fields(&without_map.encode_to_vec(), true)?;
    let mut map_entries = Vec::with_capacity(qso.extra_fields.len());
    for (key, value) in &qso.extra_fields {
        let mut entry = Vec::new();
        encode_bytes_field(1, key.as_bytes(), &mut entry);
        encode_bytes_field(2, value.as_bytes(), &mut entry);
        map_entries.push(entry);
    }
    map_entries.sort_unstable();
    for entry in map_entries {
        let mut field = Vec::new();
        encode_bytes_field(80, &entry, &mut field);
        fields.push((80, field));
    }
    sort_fields(&mut fields);
    let mut hash = Sha256::new();
    hash.update(PREFIX);
    for (_, field) in fields {
        hash.update(field);
    }
    hash.update([u8::from(sync_to_qrz), u8::from(sync_to_lotw)]);
    Ok(hash.finalize().into())
}

fn encode_varint(mut value: u64, output: &mut Vec<u8>) {
    while value >= 0x80 {
        output.push((value.to_le_bytes()[0] & 0x7f) | 0x80);
        value >>= 7;
    }
    output.push(value.to_le_bytes()[0]);
}

fn encode_bytes_field(tag: u64, bytes: &[u8], output: &mut Vec<u8>) {
    encode_varint((tag << 3) | 2, output);
    encode_varint(bytes.len() as u64, output);
    output.extend_from_slice(bytes);
}

fn read_varint(input: &[u8], cursor: &mut usize) -> Result<u64, &'static str> {
    let mut value = 0u64;
    for shift in (0..70).step_by(7) {
        let byte = *input.get(*cursor).ok_or("truncated protobuf varint")?;
        *cursor += 1;
        if shift == 63 && byte > 1 {
            return Err("protobuf varint overflow");
        }
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err("protobuf varint overflow")
}

fn sort_fields(fields: &mut [(u64, Vec<u8>)]) {
    // Stable sorting preserves canonical map-entry ordering for equal tags.
    fields.sort_by_key(|(tag, _)| *tag);
}

fn split_fields(input: &[u8], qso_level: bool) -> Result<Vec<(u64, Vec<u8>)>, &'static str> {
    let mut cursor = 0usize;
    let mut fields = Vec::new();
    while cursor < input.len() {
        let start = cursor;
        let key = read_varint(input, &mut cursor)?;
        let tag = key >> 3;
        if tag == 0 {
            return Err("invalid protobuf field number");
        }
        match key & 7 {
            0 => {
                read_varint(input, &mut cursor)?;
            }
            1 => cursor = cursor.checked_add(8).ok_or("protobuf length overflow")?,
            2 => {
                let length = usize::try_from(read_varint(input, &mut cursor)?)
                    .map_err(|_| "protobuf length overflow")?;
                let end = cursor
                    .checked_add(length)
                    .ok_or("protobuf length overflow")?;
                let value = input.get(cursor..end).ok_or("truncated protobuf field")?;
                if qso_level
                    && matches!(
                        tag,
                        12 | 17 | 18 | 20 | 21 | 36 | 37 | 70 | 71 | 73 | 120 | 121
                    )
                {
                    let mut nested = split_fields(value, false)?;
                    sort_fields(&mut nested);
                    let value = nested
                        .into_iter()
                        .flat_map(|(_, field)| field)
                        .collect::<Vec<_>>();
                    let mut field = Vec::new();
                    encode_bytes_field(tag, &value, &mut field);
                    fields.push((tag, field));
                    cursor = end;
                    continue;
                }
                cursor = end;
            }
            5 => cursor = cursor.checked_add(4).ok_or("protobuf length overflow")?,
            _ => return Err("unsupported protobuf wire type"),
        }
        let bytes = input.get(start..cursor).ok_or("truncated protobuf field")?;
        fields.push((tag, bytes.to_vec()));
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::qsoripper::domain::{RstReport, StationSnapshot};

    #[test]
    fn map_order_does_not_change_digest() -> Result<(), &'static str> {
        let mut one = QsoRecord::default();
        one.extra_fields.insert("é".into(), String::new());
        one.extra_fields.insert("A".into(), "line\n二".into());
        let mut two = QsoRecord::default();
        two.extra_fields.insert("A".into(), "line\n二".into());
        two.extra_fields.insert("é".into(), String::new());
        assert_eq!(
            canonical_log_qso_digest(&one, true, false)?,
            canonical_log_qso_digest(&two, true, false)?
        );
        Ok(())
    }

    #[test]
    fn optional_presence_nested_values_and_flags_change_digest() -> Result<(), &'static str> {
        let initial = QsoRecord::default();
        let initial_digest = canonical_log_qso_digest(&initial, false, false)?;
        let with_optional_zero = QsoRecord {
            worked_cq_zone: Some(0),
            ..initial.clone()
        };
        assert_ne!(
            initial_digest,
            canonical_log_qso_digest(&with_optional_zero, false, false)?
        );
        assert_ne!(
            initial_digest,
            canonical_log_qso_digest(&initial, true, false)?
        );
        assert_ne!(
            initial_digest,
            canonical_log_qso_digest(&initial, false, true)?
        );
        let nested = QsoRecord {
            station_snapshot: Some(StationSnapshot {
                profile_name: Some("夜".into()),
                ..Default::default()
            }),
            rst_sent: Some(RstReport {
                raw: "-10".into(),
                ..Default::default()
            }),
            ..initial
        };
        assert_ne!(
            initial_digest,
            canonical_log_qso_digest(&nested, false, false)?
        );
        Ok(())
    }

    #[test]
    fn shared_wire_vector() -> Result<(), &'static str> {
        let mut qso = QsoRecord {
            worked_callsign: "W1AW/8".into(),
            worked_cq_zone: Some(0),
            utc_timestamp: Some(prost_types::Timestamp {
                seconds: -1,
                nanos: 123,
            }),
            station_snapshot: Some(StationSnapshot {
                profile_name: Some("東京".into()),
                ..Default::default()
            }),
            rst_sent: Some(RstReport {
                raw: "-10".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        qso.extra_fields.insert("A".into(), String::new());
        qso.extra_fields.insert("Z".into(), "line\n二".into());
        qso.extra_fields
            .insert("B".into(), "01234567890123456789".into());
        let digest = canonical_log_qso_digest(&qso, true, false)?;
        assert_eq!(
            digest,
            [
                0xd1, 0x0e, 0xea, 0x0f, 0xed, 0xc8, 0x01, 0xcb, 0x3d, 0x45, 0xff, 0x05, 0x97, 0x74,
                0x77, 0x69, 0x3b, 0xf9, 0xce, 0x8a, 0xeb, 0xe8, 0xca, 0xcd, 0x21, 0x6a, 0x2d, 0xd1,
                0x68, 0xe5, 0xff, 0xb4
            ]
        );
        Ok(())
    }
}
