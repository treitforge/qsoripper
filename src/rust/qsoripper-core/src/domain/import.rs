//! Stable import keys derived from the original ADIF fields.

use crate::proto::qsoripper::domain::QsoRecord;

/// The engine computes this key from the source contact before local edits.
pub const FINGERPRINT_FIELD: &str = "APP_QSORIPPER_IMPORT_FINGERPRINT";
const PRODUCER_UUID: (&str, &str) = ("potacat", "APP_POTACAT_UUID");

/// The index keeps producer keys separate from local import fingerprints.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ImportKey {
    /// A registered namespace and canonical UUID.
    External(String),
    /// The original contact fingerprint.
    Fingerprint(String),
}

impl ImportKey {
    /// Accept the compact and standard UUID formats. Keep the ADIF spelling intact.
    #[must_use]
    pub fn external(qso: &QsoRecord) -> Option<Self> {
        let (producer, field) = PRODUCER_UUID;
        let raw = qso.extra_fields.get(field)?;
        if !matches!(raw.len(), 32 | 36) || !raw.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        {
            return None;
        }
        let id = uuid::Uuid::parse_str(raw).ok()?;
        (!id.is_nil()).then(|| Self::External(format!("{producer}:{id}")))
    }

    /// Read a fingerprint that the engine stored at import.
    #[must_use]
    pub fn fingerprint(qso: &QsoRecord) -> Option<Self> {
        qso.extra_fields
            .get(FINGERPRINT_FIELD)
            .cloned()
            .map(Self::Fingerprint)
    }

    /// Return keys in lookup order.
    pub fn keys(qso: &QsoRecord) -> impl Iterator<Item = Self> {
        Self::external(qso)
            .into_iter()
            .chain(Self::fingerprint(qso))
    }

    /// Existing clients can replace the full extra field map on save.
    pub fn retain_original(existing: &QsoRecord, replacement: &mut QsoRecord) {
        if let Some(value) = existing.extra_fields.get(FINGERPRINT_FIELD) {
            replacement
                .extra_fields
                .insert(FINGERPRINT_FIELD.into(), value.clone());
        }
        if Self::external(existing).is_some() {
            let field = PRODUCER_UUID.1;
            if let Some(value) = existing.extra_fields.get(field) {
                replacement.extra_fields.insert(field.into(), value.clone());
            }
        }
    }
}
