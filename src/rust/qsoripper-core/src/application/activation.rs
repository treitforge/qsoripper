//! Lifecycle and membership rules for portable operating sessions.

use super::logbook::LogbookEngine;
use crate::domain::activity::{valid_pota, valid_sota};
use crate::domain::qso::new_local_id;
use crate::proto::qsoripper::domain::{
    ActivationSession, ActivationStatus, ActivityLocation, ActivityProgram, LotwSyncStatus,
    QsoRecord, StationProfile, StationSnapshot, SyncStatus,
};
use crate::proto::qsoripper::services::{SetQsoActivationRequest, StartActivationRequest};
use crate::storage::{ActivationStore, StorageError};
use prost_types::Timestamp;
use std::collections::HashSet;
use thiserror::Error;
use uuid::Uuid;

/// Transport-independent failures. No values from the log or session notes appear in messages.
#[derive(Debug, Error)]
pub enum ActivationError {
    /// Invalid request fields.
    #[error("{0}")]
    Invalid(&'static str),
    /// The requested session or contact does not exist.
    #[error("Activation or QSO not found.")]
    NotFound,
    /// A different start already owns the operation or station context.
    #[error("An activation already uses this station context or start operation ID.")]
    Conflict,
    /// A previous change invalidated a revision or contact link.
    #[error("The activation or contact changed. Read it again before retrying.")]
    Changed,
    /// The operation is not valid in the current state.
    #[error("{0}")]
    Precondition(&'static str),
    /// Storage failed.
    #[error("Cannot access activation storage.")]
    Storage(#[from] StorageError),
}

fn now() -> Timestamp {
    let mut t = crate::utc::to_timestamp(time::OffsetDateTime::now_utc());
    t.nanos = t.nanos / 1_000_000 * 1_000_000;
    t
}

/// Canonicalize a required, non-nil UUID.
///
/// # Errors
/// Returns an error for a missing or malformed identifier.
pub fn id(value: &str) -> Result<String, ActivationError> {
    Uuid::parse_str(value)
        .ok()
        .filter(|v| !v.is_nil() && value.len() == 36)
        .map(|v| v.to_string())
        .ok_or(ActivationError::Invalid(
            "Use a non-nil UUID in hyphenated form.",
        ))
}

fn identity(profile: &StationProfile) -> (String, String) {
    let station = profile.station_callsign.trim().to_ascii_uppercase();
    let operator = profile
        .operator_callsign
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| station.clone(), str::to_ascii_uppercase);
    (station, operator)
}

/// Identify a station independently of the location supplied by a catalog.
#[must_use]
pub fn context_id(profile: &StationProfile) -> String {
    let (station, operator) = identity(profile);
    let label = profile.profile_name.as_deref().unwrap_or_default().trim();
    format!("{station}|{operator}|{label}")
}

/// Validate before opening a catalog. The first reference supplies the operating location.
///
/// # Errors
/// Rejects malformed references, multiple summits, or a mismatched primary site.
pub fn normalize_start(request: &mut StartActivationRequest) -> Result<(), ActivationError> {
    request.operation_id = id(&request.operation_id)?;
    let program = request.program();
    if request.notes.len() > 4096 || request.notes.contains('\0') {
        return Err(ActivationError::Invalid(
            "Use at most 4096 bytes of notes without NUL.",
        ));
    }
    if !(1..=33).contains(&request.references.len()) {
        return Err(ActivationError::Invalid(
            "Specify up to 32 parks and one summit.",
        ));
    }
    let mut seen = HashSet::new();
    let (mut parks, mut summits) = (0, 0);
    for (index, reference) in request.references.iter_mut().enumerate() {
        if reference.len() > 64 || !reference.is_ascii() {
            return Err(ActivationError::Invalid("Invalid activity reference."));
        }
        *reference = reference.trim_ascii().to_ascii_uppercase();
        let kind = if valid_pota(reference) {
            parks += 1;
            ActivityProgram::Pota
        } else if valid_sota(reference) {
            summits += 1;
            ActivityProgram::Sota
        } else {
            return Err(ActivationError::Invalid("Invalid activity reference."));
        };
        if (index == 0 && program != kind) || parks > 32 || summits > 1 {
            return Err(ActivationError::Invalid(
                "Invalid program or activity reference.",
            ));
        }
    }
    request.references.retain(|r| seen.insert(r.clone()));
    Ok(())
}

/// Build the effective profile from the saved site. Never copy the home address.
///
/// # Errors
/// Rejects a stored session without a station snapshot.
pub fn effective_profile(session: &ActivationSession) -> Result<StationProfile, StorageError> {
    let station = session
        .station_snapshot
        .as_ref()
        .ok_or_else(|| StorageError::CorruptData("Missing activation station.".into()))?;
    Ok(StationProfile {
        profile_name: station.profile_name.clone(),
        station_callsign: station.station_callsign.clone(),
        operator_callsign: station.operator_callsign.clone(),
        operator_name: station.operator_name.clone(),
        grid: station.grid.clone(),
        latitude: station.latitude,
        longitude: station.longitude,
        ..Default::default()
    })
}

/// Update only the local programs in the visit. Never change worked references.
///
/// # Errors
/// Rejects a conflicting local reference without an explicit replacement instruction.
pub fn link(
    qso: &mut QsoRecord,
    session: &ActivationSession,
    replace: bool,
) -> Result<(), ActivationError> {
    let parks: Vec<_> = session
        .references
        .iter()
        .filter(|r| valid_pota(r))
        .cloned()
        .collect();
    let summit = session.references.iter().find(|r| valid_sota(r));
    let primary = session
        .references
        .first()
        .is_some_and(|r| match session.program() {
            ActivityProgram::Pota => valid_pota(r),
            ActivityProgram::Sota => valid_sota(r),
            ActivityProgram::Unspecified => false,
        });
    if !primary
        || parks.len() + usize::from(summit.is_some()) != session.references.len()
        || (!replace
            && !parks.is_empty()
            && !qso.my_pota_refs.is_empty()
            && qso.my_pota_refs != parks)
        || (!replace
            && summit.is_some()
            && qso.my_sota_ref.is_some()
            && qso.my_sota_ref.as_ref() != summit)
    {
        return Err(ActivationError::Precondition(
            "The local references conflict with this activation.",
        ));
    }
    if !parks.is_empty() {
        qso.my_pota_refs = parks;
    }
    if let Some(reference) = summit {
        qso.my_sota_ref = Some(reference.clone());
    }
    qso.activation_session_id = Some(session.session_id.clone());
    Ok(())
}

impl LogbookEngine {
    /// Access the session store in this logbook.
    ///
    /// # Errors
    /// Returns an error if the storage adapter does not support sessions.
    pub fn activations(&self) -> Result<&dyn ActivationStore, StorageError> {
        self.logbook_store()
            .activations()
            .ok_or_else(|| StorageError::Unsupported("activation sessions".into()))
    }

    /// Start a visit or return its current state on retry.
    ///
    /// # Errors
    /// Rejects a missing station, an incompatible retry, or a second active session.
    pub async fn start_activation(
        &self,
        profile: &StationProfile,
        mut request: StartActivationRequest,
        site: Option<ActivityLocation>,
    ) -> Result<ActivationSession, ActivationError> {
        normalize_start(&mut request)?;
        let (station, operator) = identity(profile);
        if station.is_empty() || station.contains('|') || operator.contains('|') {
            return Err(ActivationError::Precondition(
                "Select a station profile first.",
            ));
        }
        let reference = request
            .references
            .first()
            .ok_or(ActivationError::Invalid("Specify a reference."))?;
        let location = site
            .filter(|s| s.program == request.program && s.reference == *reference)
            .unwrap_or_else(|| ActivityLocation {
                program: request.program,
                reference: reference.clone(),
                ..Default::default()
            });
        let snapshot = StationSnapshot {
            profile_name: profile.profile_name.clone(),
            station_callsign: station,
            operator_callsign: Some(operator),
            operator_name: profile.operator_name.clone(),
            grid: (!location.grid.is_empty()).then(|| location.grid.clone()),
            latitude: location.coordinates.as_ref().map(|p| p.latitude),
            longitude: location.coordinates.as_ref().map(|p| p.longitude),
            altitude_meters: location.altitude_meters,
            activity_location: Some(Box::new(location)),
            ..Default::default()
        };
        let stamp = now();
        let session = ActivationSession {
            session_id: new_local_id(),
            program: request.program,
            references: request.references,
            station_context_id: context_id(profile),
            station_snapshot: Some(snapshot),
            status: ActivationStatus::Active as i32,
            notes: request.notes,
            revision: 1,
            started_at: Some(stamp),
            ended_at: None,
            created_at: Some(stamp),
            updated_at: Some(stamp),
            start_operation_id: request.operation_id,
        };
        let store = self.activations()?;
        if store.try_start(&session).await? {
            return Ok(session);
        }
        // A catalog refresh or an intervening stop cannot change the identity of a retry.
        store
            .by_operation(&session.start_operation_id)
            .await?
            .filter(|previous| {
                previous.station_context_id == session.station_context_id
                    && previous.program == session.program
                    && previous.references == session.references
                    && previous.notes == session.notes
            })
            .ok_or(ActivationError::Conflict)
    }

    /// Read a visit by its permanent ID.
    ///
    /// # Errors
    /// Rejects an invalid ID or a missing session.
    pub async fn activation(&self, session_id: &str) -> Result<ActivationSession, ActivationError> {
        self.activations()?
            .get(&id(session_id)?)
            .await?
            .ok_or(ActivationError::NotFound)
    }

    /// Stop or resume exactly one revision. Only the immediately repeated change is a replay.
    ///
    /// # Errors
    /// Rejects a stale change, a different station, or a competing session.
    pub async fn transition_activation(
        &self,
        profile: &StationProfile,
        session_id: &str,
        revision: u64,
        resume: bool,
    ) -> Result<ActivationSession, ActivationError> {
        if revision == 0 || revision >= i64::MAX as u64 {
            return Err(ActivationError::Invalid(
                "Specify a valid expected revision.",
            ));
        }
        let mut session = self.activation(session_id).await?;
        if session.station_context_id != context_id(profile) {
            return Err(ActivationError::Precondition(
                "Select the original station context.",
            ));
        }
        let target = if resume {
            ActivationStatus::Active
        } else {
            ActivationStatus::Closed
        };
        if session.status() == target
            && (session.revision == revision || session.revision == revision + 1)
        {
            return Ok(session);
        }
        if session.revision != revision {
            return Err(ActivationError::Changed);
        }
        let stamp = now();
        session.status = target as i32;
        session.revision += 1;
        session.updated_at = Some(stamp);
        session.ended_at = (!resume).then_some(stamp);
        if self
            .activations()?
            .try_transition(&session, revision)
            .await?
        {
            return Ok(session);
        }
        let current = self.activation(session_id).await?;
        if current.revision == revision + 1 && current.status() == target {
            Ok(current)
        } else if current.revision == revision {
            Err(ActivationError::Conflict)
        } else {
            Err(ActivationError::Changed)
        }
    }

    /// Correct the link with a compare-and-swap write. Unlinking keeps the recorded facts.
    ///
    /// # Errors
    /// Rejects missing or deleted QSOs, stale links, and conflicting local references.
    pub async fn set_qso_activation(
        &self,
        request: SetQsoActivationRequest,
    ) -> Result<QsoRecord, ActivationError> {
        let local_id = request.local_id.trim();
        if local_id.is_empty() {
            return Err(ActivationError::Invalid("Specify the QSO local ID."));
        }
        let expected = request.expected_session_id.as_deref().map(id).transpose()?;
        let wanted = request.session_id.as_deref().map(id).transpose()?;
        let store = self.logbook_store();
        let original = store
            .get_qso(local_id)
            .await?
            .ok_or(ActivationError::NotFound)?;
        if original.deleted_at.is_some() {
            return Err(ActivationError::Precondition("Restore the QSO first."));
        }
        if original.activation_session_id == wanted {
            return Ok(original);
        }
        if original.activation_session_id != expected {
            return Err(ActivationError::Changed);
        }
        let mut updated = original.clone();
        if let Some(next) = wanted {
            let session = self.activation(&next).await?;
            if !session.station_snapshot.as_ref().is_some_and(|s| {
                s.station_callsign
                    .eq_ignore_ascii_case(original.station_callsign.trim())
            }) {
                return Err(ActivationError::Precondition(
                    "The QSO belongs to a different station.",
                ));
            }
            link(&mut updated, &session, request.replace_local_references)?;
        } else {
            updated.activation_session_id = None;
        }
        if updated.my_pota_refs != original.my_pota_refs
            || updated.my_sota_ref != original.my_sota_ref
        {
            if updated.sync_status() == SyncStatus::Synced {
                updated.sync_status = SyncStatus::Modified as i32;
            }
            if matches!(
                updated.lotw_sync_status(),
                LotwSyncStatus::Uploaded | LotwSyncStatus::Confirmed
            ) {
                updated.lotw_sync_status = LotwSyncStatus::Modified as i32;
            }
        }
        updated.updated_at = Some(now());
        if !store.update_qso_if_unchanged(&original, &updated).await? {
            return Err(ActivationError::Changed);
        }
        Ok(updated)
    }
}
