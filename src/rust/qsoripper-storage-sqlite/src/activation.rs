//! One partial unique index arbitrates starts and resumes across engine processes.

use super::{
    encode_message, execute_statement, map_sqlite_error, prepare_statement, query_optional,
    timestamp_to_millis, SqliteStorage,
};
use prost::Message;
use qsoripper_core::proto::qsoripper::domain::ActivationSession;
use qsoripper_core::storage::{ActivationStore, StorageError};
use sqlite::{State, Value};

fn decode(bytes: &[u8]) -> Result<ActivationSession, StorageError> {
    ActivationSession::decode(bytes)
        .map_err(|_| StorageError::CorruptData("Invalid activation session.".into()))
}

impl SqliteStorage {
    fn read_activation(
        &self,
        sql: &str,
        key: &str,
    ) -> Result<Option<ActivationSession>, StorageError> {
        let connection = self.connection()?;
        let payload = query_optional::<Vec<u8>>(&connection, sql, &[Value::from(key)], 0)
            .map_err(map_sqlite_error)?;
        payload.as_deref().map(decode).transpose()
    }
}

fn revision(value: u64) -> Result<Value, StorageError> {
    i64::try_from(value)
        .map(Value::Integer)
        .map_err(|_| StorageError::backend("Invalid session revision."))
}

#[tonic::async_trait]
impl ActivationStore for SqliteStorage {
    async fn qso_count(&self, id: &str) -> Result<u64, StorageError> {
        let connection = self.connection()?;
        let count = query_optional::<i64>(
            &connection,
            "SELECT COUNT(*) FROM qsos WHERE activation_session_id = ? AND deleted_at_ms IS NULL",
            &[Value::from(id)],
            0,
        )
        .map_err(map_sqlite_error)?
        .unwrap_or(0);
        u64::try_from(count).map_err(|_| StorageError::backend("Invalid activation count."))
    }

    async fn active(&self, context: &str) -> Result<Option<ActivationSession>, StorageError> {
        self.read_activation(
            "SELECT record FROM activation_sessions WHERE context_id=? AND status=1",
            context,
        )
    }

    async fn get(&self, id: &str) -> Result<Option<ActivationSession>, StorageError> {
        self.read_activation(
            "SELECT record FROM activation_sessions WHERE session_id=?",
            id,
        )
    }

    async fn by_operation(
        &self,
        operation: &str,
    ) -> Result<Option<ActivationSession>, StorageError> {
        self.read_activation(
            "SELECT record FROM activation_sessions WHERE operation_id=?",
            operation,
        )
    }

    async fn list(&self, limit: u32, offset: u32) -> Result<Vec<ActivationSession>, StorageError> {
        let connection = self.connection()?;
        let mut stmt = prepare_statement(
            &connection,
            "SELECT record FROM activation_sessions
             ORDER BY started_at_ms DESC, session_id DESC LIMIT ? OFFSET ?",
            &[
                Value::Integer(i64::from(limit)),
                Value::Integer(i64::from(offset)),
            ],
        )
        .map_err(map_sqlite_error)?;
        let mut rows = Vec::new();
        while stmt.next().map_err(map_sqlite_error)? == State::Row {
            rows.push(decode(
                &stmt.read::<Vec<u8>, _>(0).map_err(map_sqlite_error)?,
            )?);
        }
        Ok(rows)
    }

    async fn try_start(&self, session: &ActivationSession) -> Result<bool, StorageError> {
        let connection = self.connection()?;
        let changed = execute_statement(
            &connection,
            "INSERT INTO activation_sessions
             (session_id, operation_id, context_id, status, revision, started_at_ms, record)
             VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
            &[
                Value::from(session.session_id.as_str()),
                Value::from(session.start_operation_id.as_str()),
                Value::from(session.station_context_id.as_str()),
                Value::Integer(i64::from(session.status)),
                revision(session.revision)?,
                Value::from(timestamp_to_millis(session.started_at.as_ref())),
                Value::Binary(encode_message(session)),
            ],
        )
        .map_err(map_sqlite_error)?;
        Ok(changed == 1)
    }

    async fn try_transition(
        &self,
        session: &ActivationSession,
        expected_revision: u64,
    ) -> Result<bool, StorageError> {
        let connection = self.connection()?;
        let changed = execute_statement(
            &connection,
            "UPDATE OR IGNORE activation_sessions SET status=?, revision=?, record=?
             WHERE session_id=? AND context_id=? AND revision=?",
            &[
                Value::Integer(i64::from(session.status)),
                revision(session.revision)?,
                Value::Binary(encode_message(session)),
                Value::from(session.session_id.as_str()),
                Value::from(session.station_context_id.as_str()),
                revision(expected_revision)?,
            ],
        )
        .map_err(map_sqlite_error)?;
        Ok(changed == 1)
    }
}
