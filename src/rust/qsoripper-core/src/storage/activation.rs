//! Atomic session writes and indexed retrieval for a single logbook.

use super::StorageError;
use crate::proto::qsoripper::domain::ActivationSession;

/// The caller decides lifecycle rules. The store enforces uniqueness and revision checks.
#[tonic::async_trait]
pub trait ActivationStore: Send + Sync {
    /// Count only contacts that an activation export would include.
    async fn qso_count(&self, id: &str) -> Result<u64, StorageError>;

    /// Find an active session for the current station and operator.
    async fn active(&self, context: &str) -> Result<Option<ActivationSession>, StorageError>;

    /// Read one session, including a closed session.
    async fn get(&self, id: &str) -> Result<Option<ActivationSession>, StorageError>;

    /// Read the current state of a previous start operation.
    async fn by_operation(
        &self,
        operation: &str,
    ) -> Result<Option<ActivationSession>, StorageError>;

    /// Read a page in reverse creation order.
    async fn list(&self, limit: u32, offset: u32) -> Result<Vec<ActivationSession>, StorageError>;

    /// Return false on an existing ID, operation, or active context.
    async fn try_start(&self, session: &ActivationSession) -> Result<bool, StorageError>;

    /// Return false if the revision changed or another session owns the context.
    async fn try_transition(
        &self,
        session: &ActivationSession,
        expected_revision: u64,
    ) -> Result<bool, StorageError>;
}
