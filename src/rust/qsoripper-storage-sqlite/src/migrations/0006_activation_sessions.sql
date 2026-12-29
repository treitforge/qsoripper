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
