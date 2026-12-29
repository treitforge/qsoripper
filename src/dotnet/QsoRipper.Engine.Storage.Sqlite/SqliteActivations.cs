using Google.Protobuf;
using Microsoft.Data.Sqlite;
using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage.Sqlite;

public sealed partial class SqliteStorage : IActivationStore
{
    private void ApplyActivationMigration()
    {
        using var transaction = _connection.BeginTransaction(deferred: false);
        using var cmd = _connection.CreateCommand();
        cmd.Transaction = transaction;
        cmd.CommandText = """
            CREATE TABLE IF NOT EXISTS activation_sessions (
                session_id TEXT PRIMARY KEY NOT NULL,
                operation_id TEXT NOT NULL UNIQUE,
                context_id TEXT NOT NULL,
                status INTEGER NOT NULL,
                revision INTEGER NOT NULL,
                started_at_ms INTEGER NOT NULL,
                record BLOB NOT NULL
            );
            CREATE UNIQUE INDEX IF NOT EXISTS idx_activation_active ON activation_sessions(context_id) WHERE status = 1;
            CREATE INDEX IF NOT EXISTS idx_activation_start ON activation_sessions(started_at_ms DESC, session_id DESC);
            """;
        cmd.ExecuteNonQuery();
        if (!HasColumn("qsos", "activation_session_id", transaction))
        {
            cmd.CommandText = "ALTER TABLE qsos ADD COLUMN activation_session_id TEXT REFERENCES activation_sessions(session_id)";
            cmd.ExecuteNonQuery();
        }
        cmd.CommandText = "CREATE INDEX IF NOT EXISTS idx_qsos_activation ON qsos(activation_session_id, utc_timestamp_ms, local_id) WHERE activation_session_id IS NOT NULL";
        cmd.ExecuteNonQuery();
        transaction.Commit();
    }

    private enum SessionKey { ActiveContext, Id, Operation }

    public ValueTask<ulong> CountActivationQsosAsync(string sessionId)
    {
        lock (_lock)
        {
            ThrowIfDisposed();
            using var cmd = _connection.CreateCommand();
            cmd.CommandText = "SELECT COUNT(*) FROM qsos WHERE activation_session_id = $id AND deleted_at_ms IS NULL";
            cmd.Parameters.AddWithValue("$id", sessionId);
            return ValueTask.FromResult(checked((ulong)(long)cmd.ExecuteScalar()!));
        }
    }

    public ValueTask<ActivationSession?> GetActiveActivationAsync(string contextId) =>
        ReadActivation(SessionKey.ActiveContext, contextId);

    public ValueTask<ActivationSession?> GetActivationAsync(string sessionId) =>
        ReadActivation(SessionKey.Id, sessionId);

    public ValueTask<ActivationSession?> GetActivationByOperationAsync(string operationId) =>
        ReadActivation(SessionKey.Operation, operationId);

    private ValueTask<ActivationSession?> ReadActivation(SessionKey kind, string key)
    {
        lock (_lock)
        {
            ThrowIfDisposed();
            using var cmd = _connection.CreateCommand();
            switch (kind)
            {
                case SessionKey.ActiveContext:
                    cmd.CommandText = "SELECT record FROM activation_sessions WHERE context_id=$key AND status=1";
                    break;
                case SessionKey.Id:
                    cmd.CommandText = "SELECT record FROM activation_sessions WHERE session_id=$key";
                    break;
                case SessionKey.Operation:
                    cmd.CommandText = "SELECT record FROM activation_sessions WHERE operation_id=$key";
                    break;
                default:
                    throw new ArgumentOutOfRangeException(nameof(kind));
            }
            cmd.Parameters.AddWithValue("$key", key);
            return ValueTask.FromResult(cmd.ExecuteScalar() is byte[] record ? ActivationSession.Parser.ParseFrom(record) : null);
        }
    }

    public ValueTask<IReadOnlyList<ActivationSession>> ListActivationsAsync(int limit, int offset)
    {
        lock (_lock)
        {
            ThrowIfDisposed();
            using var cmd = _connection.CreateCommand();
            cmd.CommandText = "SELECT record FROM activation_sessions ORDER BY started_at_ms DESC, session_id DESC LIMIT $limit OFFSET $offset";
            cmd.Parameters.AddWithValue("$limit", limit);
            cmd.Parameters.AddWithValue("$offset", offset);
            using var reader = cmd.ExecuteReader();
            var rows = new List<ActivationSession>();
            while (reader.Read())
            {
                rows.Add(ActivationSession.Parser.ParseFrom((byte[])reader[0]));
            }
            return ValueTask.FromResult<IReadOnlyList<ActivationSession>>(rows);
        }
    }

    public ValueTask<bool> TryStartActivationAsync(ActivationSession session)
    {
        ArgumentNullException.ThrowIfNull(session);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var cmd = _connection.CreateCommand();
            cmd.CommandText = """
                INSERT INTO activation_sessions (session_id, operation_id, context_id, status, revision, started_at_ms, record)
                VALUES ($id, $operation, $context, $status, $revision, $started, $record) ON CONFLICT DO NOTHING
                """;
            BindSession(cmd, session);
            cmd.Parameters.AddWithValue("$operation", session.StartOperationId);
            cmd.Parameters.AddWithValue("$started", session.StartedAt.ToDateTimeOffset().ToUnixTimeMilliseconds());
            return ValueTask.FromResult(cmd.ExecuteNonQuery() == 1);
        }
    }

    public ValueTask<bool> TryTransitionActivationAsync(ActivationSession session, ulong expectedRevision)
    {
        ArgumentNullException.ThrowIfNull(session);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var cmd = _connection.CreateCommand();
            cmd.CommandText = """
                UPDATE OR IGNORE activation_sessions SET status=$status, revision=$revision, record=$record
                WHERE session_id=$id AND context_id=$context AND revision=$expected
                """;
            BindSession(cmd, session);
            cmd.Parameters.AddWithValue("$expected", checked((long)expectedRevision));
            return ValueTask.FromResult(cmd.ExecuteNonQuery() == 1);
        }
    }

    private static void BindSession(SqliteCommand cmd, ActivationSession session)
    {
        cmd.Parameters.AddWithValue("$id", session.SessionId);
        cmd.Parameters.AddWithValue("$context", session.StationContextId);
        cmd.Parameters.AddWithValue("$status", (int)session.Status);
        cmd.Parameters.AddWithValue("$revision", checked((long)session.Revision));
        cmd.Parameters.AddWithValue("$record", session.ToByteArray());
    }
}
