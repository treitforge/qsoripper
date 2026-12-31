//! Storage state for idempotent QSO creation.

/// The provider for a create operation sync.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CreateSyncProvider {
    /// QRZ logbook synchronization.
    Qrz,
    /// `LoTW` synchronization.
    Lotw,
}

impl CreateSyncProvider {
    /// Stable provider number shared by the storage adapters.
    #[must_use]
    pub const fn number(self) -> u8 {
        match self {
            Self::Qrz => 1,
            Self::Lotw => 2,
        }
    }
}

/// Select the cross-engine lock stripe for a QSO upload.
///
/// The byte framing is part of the on-disk coordination protocol.
#[must_use]
pub fn upload_lock_stripe(logbook_id: &str, provider: CreateSyncProvider, local_id: &str) -> u8 {
    use sha2::{Digest, Sha256};

    let mut hash = Sha256::new();
    hash.update(b"qsoripper-upload-lock-v1\0");
    let mut append = |value: &str| {
        let len = u32::try_from(value.len()).unwrap_or(u32::MAX);
        hash.update(len.to_be_bytes());
        hash.update(value.as_bytes());
    };
    append(logbook_id);
    // End the closure's mutable borrow before adding the provider byte.
    hash.update([provider.number()]);
    let len = u32::try_from(local_id.len()).unwrap_or(u32::MAX);
    hash.update(len.to_be_bytes());
    hash.update(local_id.as_bytes());
    hash.finalize().first().copied().unwrap_or_default() & 63
}

/// Persisted intent to upload a particular QSO snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct UploadClaim {
    /// Provider for the upload.
    pub provider: CreateSyncProvider,
    /// Opaque revision of this attempt.
    pub revision: String,
    /// Record as it existed before the provider call.
    pub attempted_qso: crate::proto::qsoripper::domain::QsoRecord,
    /// UTC creation time of the claim.
    pub attempted_at: prost_types::Timestamp,
    /// Create journal entry that owns this claim, when applicable.
    pub create_operation_id: Option<String>,
}

/// Known result of one upload attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UploadCompletion {
    /// The provider confirmed the upload.
    Succeeded {
        /// Confirmed QRZ record ID for QRZ uploads.
        qrz_logid: Option<String>,
    },
    /// The provider was not contacted.
    NotSent,
    /// TQSL could not start or confirmed that it processed no contacts.
    LotwNotSent,
    /// The provider may have applied the upload.
    Unknown,
}

/// Current UTC time for durable upload records.
#[must_use]
pub fn upload_timestamp() -> prost_types::Timestamp {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    prost_types::Timestamp {
        seconds: i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX),
        nanos: i32::try_from(elapsed.subsec_nanos()).unwrap_or(0),
    }
}

/// A missing sent flag permits normal sync. An explicit negative flag prevents it.
#[must_use]
pub fn lotw_upload_excluded(qso: &crate::proto::qsoripper::domain::QsoRecord) -> bool {
    use crate::proto::qsoripper::domain::QslStatus;
    qso.lotw_sent == Some(false)
        || matches!(
            QslStatus::try_from(qso.lotw_sent_status),
            Ok(QslStatus::No | QslStatus::Ignore) | Err(_)
        )
}

/// Check provider eligibility against the latest stored record.
#[must_use]
pub fn upload_is_eligible(
    qso: &crate::proto::qsoripper::domain::QsoRecord,
    provider: CreateSyncProvider,
) -> bool {
    use crate::proto::qsoripper::domain::{LotwSyncStatus, SyncStatus};
    if qso.deleted_at.is_some() {
        return false;
    }
    match provider {
        CreateSyncProvider::Qrz => matches!(
            SyncStatus::try_from(qso.sync_status),
            Ok(SyncStatus::LocalOnly | SyncStatus::Modified)
        ),
        CreateSyncProvider::Lotw => {
            !lotw_upload_excluded(qso)
                && matches!(
                    LotwSyncStatus::try_from(qso.lotw_sync_status),
                    Ok(LotwSyncStatus::LocalOnly
                        | LotwSyncStatus::Queued
                        | LotwSyncStatus::Modified
                        | LotwSyncStatus::Failed)
                )
        }
    }
}

/// Normalize numeric QRZ IDs without limiting their length.
#[must_use]
pub fn normalize_qrz_logid(id: &str) -> &str {
    if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
        return id;
    }
    let trimmed = id.trim_start_matches('0');
    if trimmed.is_empty() {
        "0"
    } else {
        trimmed
    }
}

/// Check whether a QSO can be linked to a QRZ record by either engine.
///
/// Older records can carry the QRZ ID in an extra field. The engine startup
/// repair can move either legacy field to the dedicated QRZ ID field.
#[must_use]
pub fn qso_uses_qrz_logid(qso: &crate::proto::qsoripper::domain::QsoRecord, logid: &str) -> bool {
    if let Some(dedicated) = qso.qrz_logid.as_deref().filter(|id| !id.trim().is_empty()) {
        return normalize_qrz_logid(dedicated) == normalize_qrz_logid(logid);
    }
    ["APP_QRZLOG_LOGID", "APP_QRZ_LOGID"]
        .iter()
        .filter_map(|key| qso.extra_fields.get(*key))
        .any(|value| {
            normalize_qrz_logid(value) == normalize_qrz_logid(logid)
                || normalize_qrz_logid(value.trim()) == normalize_qrz_logid(logid)
        })
}

/// Return a usable stored QRZ ID before starting an upload.
///
/// # Errors
///
/// Returns an error for an invalid nonempty ID.
pub fn known_qrz_logid(
    qso: &crate::proto::qsoripper::domain::QsoRecord,
) -> Result<Option<&str>, super::StorageError> {
    match qso.qrz_logid.as_deref() {
        None | Some("") => Ok(None),
        Some(id) if id.trim().is_empty() => Err(super::StorageError::CorruptData(
            "The stored QRZ record ID is blank.".into(),
        )),
        Some(id) if !is_valid_qrz_logid(id) => Err(super::StorageError::CorruptData(
            "The stored QRZ record ID is invalid.".into(),
        )),
        Some(id) => Ok(Some(id)),
    }
}

/// Check whether a QRZ record ID can safely appear in a provider request.
#[must_use]
pub fn is_valid_qrz_logid(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// Clear a pending remote delete only when no remote identity is present.
/// Keep invalid or legacy IDs so that a remote record is not overlooked.
pub fn clear_unneeded_remote_delete(qso: &mut crate::proto::qsoripper::domain::QsoRecord) -> bool {
    let no_legacy_id = ["APP_QRZLOG_LOGID", "APP_QRZ_LOGID"]
        .iter()
        .all(|key| qso.extra_fields.get(*key).is_none_or(String::is_empty));
    if qso.deleted_at.is_some()
        && qso.pending_remote_delete
        && qso.qrz_logid.as_deref().is_none_or(str::is_empty)
        && no_legacy_id
    {
        qso.pending_remote_delete = false;
        return true;
    }
    false
}

/// Apply a confirmed provider result without replacing later operator edits.
///
/// # Errors
///
/// Returns an error if a QRZ result has no remote record ID.
pub fn apply_upload_success(
    current: &mut crate::proto::qsoripper::domain::QsoRecord,
    claim: &UploadClaim,
    qrz_logid: Option<&str>,
) -> Result<(), super::StorageError> {
    use crate::proto::qsoripper::domain::{LotwSyncStatus, QslStatus, SyncStatus};
    fn operator_content(
        qso: &crate::proto::qsoripper::domain::QsoRecord,
    ) -> crate::proto::qsoripper::domain::QsoRecord {
        let mut value = qso.clone();
        value.qrz_logid = None;
        value.qrz_bookid = None;
        value.pending_remote_delete = false;
        value.sync_status = 0;
        value.lotw_sent = None;
        value.lotw_received = None;
        value.lotw_sent_status = 0;
        value.lotw_received_status = 0;
        value.lotw_sent_date = None;
        value.lotw_received_date = None;
        value.lotw_sync_status = 0;
        value
    }
    let unchanged = crate::domain::qso::qso_semantically_equal(
        &operator_content(current),
        &operator_content(&claim.attempted_qso),
    );
    match claim.provider {
        CreateSyncProvider::Qrz => {
            let id = qrz_logid
                .filter(|id| !id.trim().is_empty())
                .ok_or_else(|| {
                    super::StorageError::backend("A confirmed QRZ upload requires its remote ID")
                })?;
            if !is_valid_qrz_logid(id) {
                return Err(super::StorageError::backend(
                    "A confirmed QRZ upload has an invalid remote ID",
                ));
            }
            current.qrz_logid = Some(id.to_string());
            if current.sync_status != SyncStatus::Conflict as i32 {
                current.sync_status = if unchanged && current.deleted_at.is_none() {
                    SyncStatus::Synced as i32
                } else {
                    SyncStatus::Modified as i32
                };
            }
        }
        CreateSyncProvider::Lotw => {
            // The operator can exclude future uploads while this attempt is in flight.
            if !lotw_upload_excluded(current) {
                current.lotw_sent = Some(true);
                current.lotw_sent_status = QslStatus::Yes as i32;
            }
            current.lotw_sent_date = Some(upload_timestamp());
            if current.lotw_sync_status != LotwSyncStatus::Confirmed as i32
                && current.lotw_sync_status != LotwSyncStatus::Conflict as i32
            {
                current.lotw_sync_status = if unchanged {
                    LotwSyncStatus::Uploaded as i32
                } else {
                    LotwSyncStatus::Modified as i32
                };
            }
        }
    }
    Ok(())
}

/// A previously committed create operation, independent of the QSO lifetime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateOperation {
    /// Caller-selected operation UUID.
    pub operation_id: String,
    /// Versioned digest of the frozen request.
    pub request_digest: Vec<u8>,
    /// ID assigned to the original QSO.
    pub local_id: String,
    /// QRZ synchronization state.
    pub qrz_sync_state: i32,
    /// `LoTW` synchronization state.
    pub lotw_sync_state: i32,
    /// Remote QSO ID when synchronization succeeded.
    pub qrz_logid: Option<String>,
}

/// Result of atomically checking and inserting an operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreateOnceResult {
    /// The operation and QSO were inserted together.
    Inserted(CreateOperation),
    /// An identical operation was already committed.
    Replayed(CreateOperation),
    /// The operation ID was already used for another request.
    DifferentRequest,
    /// The active logbook differs from the expected one.
    WrongLogbook,
}

#[cfg(test)]
mod tests {
    use super::{normalize_qrz_logid, qso_uses_qrz_logid, upload_lock_stripe, CreateSyncProvider};
    use crate::proto::qsoripper::domain::QsoRecord;

    #[test]
    fn numeric_ids_normalize_without_parsing_or_changing_other_ids() {
        for (raw, expected) in [
            ("000123", "123"),
            ("0000", "0"),
            (
                "000999999999999999999999999999999999",
                "999999999999999999999999999999999",
            ),
            ("0a1", "0a1"),
            (" 0001 ", " 0001 "),
            ("", ""),
        ] {
            assert_eq!(normalize_qrz_logid(raw), expected);
        }
        let mut record = QsoRecord::default();
        record
            .extra_fields
            .insert("APP_QRZLOG_LOGID".into(), " 000123 ".into());
        assert!(qso_uses_qrz_logid(&record, "123"));
        assert!(!qso_uses_qrz_logid(&record, "124"));
    }

    #[test]
    fn upload_lock_framing_matches_shared_vector() {
        assert_eq!(
            upload_lock_stripe(
                "00000000-0000-0000-0000-000000000001",
                CreateSyncProvider::Qrz,
                "K7AA"
            ),
            0x3e
        );
    }
}
