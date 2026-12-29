//! Store session state and both unique indexes under the logbook lock.

use super::MemoryStorage;
use qsoripper_core::proto::qsoripper::domain::{ActivationSession, ActivationStatus};
use qsoripper_core::storage::{ActivationStore, StorageError};
use std::collections::BTreeMap;

#[derive(Debug, Default)]
pub(super) struct Sessions {
    by_id: BTreeMap<String, ActivationSession>,
    operations: BTreeMap<String, String>,
    active: BTreeMap<String, String>,
}

#[tonic::async_trait]
impl ActivationStore for MemoryStorage {
    async fn qso_count(&self, id: &str) -> Result<u64, StorageError> {
        let state = self.state.read().await;
        Ok(state
            .qsos
            .values()
            .filter(|q| q.deleted_at.is_none() && q.activation_session_id.as_deref() == Some(id))
            .count() as u64)
    }

    async fn active(&self, context: &str) -> Result<Option<ActivationSession>, StorageError> {
        let state = self.state.read().await;
        let sessions = &state.activations;
        Ok(sessions
            .active
            .get(context)
            .and_then(|id| sessions.by_id.get(id))
            .cloned())
    }

    async fn get(&self, id: &str) -> Result<Option<ActivationSession>, StorageError> {
        Ok(self.state.read().await.activations.by_id.get(id).cloned())
    }

    async fn by_operation(
        &self,
        operation: &str,
    ) -> Result<Option<ActivationSession>, StorageError> {
        let state = self.state.read().await;
        let sessions = &state.activations;
        Ok(sessions
            .operations
            .get(operation)
            .and_then(|id| sessions.by_id.get(id))
            .cloned())
    }

    async fn list(&self, limit: u32, offset: u32) -> Result<Vec<ActivationSession>, StorageError> {
        let state = self.state.read().await;
        let mut rows: Vec<_> = state.activations.by_id.values().collect();
        let started = |s: &ActivationSession| s.started_at.map(|t| (t.seconds, t.nanos));
        rows.sort_unstable_by(|a, b| {
            started(b)
                .cmp(&started(a))
                .then_with(|| b.session_id.cmp(&a.session_id))
        });
        Ok(rows
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .cloned()
            .collect())
    }

    async fn try_start(&self, session: &ActivationSession) -> Result<bool, StorageError> {
        let mut state = self.state.write().await;
        let sessions = &mut state.activations;
        if sessions.by_id.contains_key(&session.session_id)
            || sessions
                .operations
                .contains_key(&session.start_operation_id)
            || sessions.active.contains_key(&session.station_context_id)
        {
            return Ok(false);
        }
        sessions.active.insert(
            session.station_context_id.clone(),
            session.session_id.clone(),
        );
        sessions.operations.insert(
            session.start_operation_id.clone(),
            session.session_id.clone(),
        );
        sessions
            .by_id
            .insert(session.session_id.clone(), session.clone());
        Ok(true)
    }

    async fn try_transition(
        &self,
        session: &ActivationSession,
        expected_revision: u64,
    ) -> Result<bool, StorageError> {
        let mut state = self.state.write().await;
        let sessions = &mut state.activations;
        let Some(stored) = sessions.by_id.get_mut(&session.session_id) else {
            return Ok(false);
        };
        if stored.revision != expected_revision
            || stored.station_context_id != session.station_context_id
        {
            return Ok(false);
        }
        if session.status() == ActivationStatus::Active {
            if sessions.active.contains_key(&session.station_context_id) {
                return Ok(false);
            }
            sessions.active.insert(
                session.station_context_id.clone(),
                session.session_id.clone(),
            );
        } else {
            sessions.active.remove(&session.station_context_id);
        }
        stored.clone_from(session);
        Ok(true)
    }
}
