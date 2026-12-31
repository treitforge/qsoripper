using System.Globalization;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Microsoft.Data.Sqlite;
using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage.Sqlite;

/// <summary>
/// SQLite-backed implementation of <see cref="IEngineStorage"/>.
/// Thread-safe via <see cref="Lock"/> around the single connection (same pattern as the Rust Mutex&lt;Connection&gt;).
/// QSO records and lookup results are stored as protobuf binary blobs with indexed columns for SQL filtering.
/// </summary>
public sealed partial class SqliteStorage : IEngineStorage, ILogbookStore, ILookupSnapshotStore, IDisposable
{
    private static QsoRecord DecodeQso(byte[] bytes)
    {
        // Upgrade legacy records on read. The next write persists the dedicated fields.
        var record = QsoRecord.Parser.ParseFrom(bytes);
        ActivityReferences.Normalize(record);
        return record;
    }

    private const string MigrationSql =
        """
        CREATE TABLE IF NOT EXISTS qsos (
            local_id TEXT PRIMARY KEY NOT NULL,
            qrz_logid TEXT,
            qrz_bookid TEXT,
            station_callsign TEXT NOT NULL,
            worked_callsign TEXT NOT NULL,
            utc_timestamp_ms INTEGER,
            band INTEGER NOT NULL,
            mode INTEGER NOT NULL,
            contest_id TEXT,
            created_at_ms INTEGER,
            updated_at_ms INTEGER,
            sync_status INTEGER NOT NULL,
            record BLOB NOT NULL,
            deleted_at_ms INTEGER,
            pending_remote_delete INTEGER NOT NULL DEFAULT 0
        );

        CREATE INDEX IF NOT EXISTS idx_qsos_station_callsign ON qsos (station_callsign);
        CREATE INDEX IF NOT EXISTS idx_qsos_worked_callsign ON qsos (worked_callsign);
        CREATE INDEX IF NOT EXISTS idx_qsos_utc_timestamp_ms ON qsos (utc_timestamp_ms);
        CREATE INDEX IF NOT EXISTS idx_qsos_band ON qsos (band);
        CREATE INDEX IF NOT EXISTS idx_qsos_mode ON qsos (mode);
        CREATE INDEX IF NOT EXISTS idx_qsos_contest_id ON qsos (contest_id);
        CREATE INDEX IF NOT EXISTS idx_qsos_sync_status ON qsos (sync_status);
        CREATE INDEX IF NOT EXISTS idx_qsos_qrz_logid ON qsos (qrz_logid);
        CREATE INDEX IF NOT EXISTS idx_qsos_qrz_logid_normalized ON qsos
            (CASE WHEN qrz_logid <> '' AND qrz_logid NOT GLOB '*[^0-9]*' THEN COALESCE(NULLIF(ltrim(qrz_logid,'0'),''),'0') ELSE qrz_logid END);
        CREATE INDEX IF NOT EXISTS idx_qsos_legacy_qrz_candidates ON qsos (local_id)
            WHERE (instr(record,X'4150505F51525A4C4F475F4C4F474944')>0 OR instr(record,X'4150505F51525A5F4C4F474944')>0);
        CREATE INDEX IF NOT EXISTS idx_qsos_worked_callsign_upper ON qsos (UPPER(worked_callsign));

        CREATE TABLE IF NOT EXISTS qso_logbook_identity (
            singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
            logbook_id TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS qso_create_operations (
            operation_id TEXT PRIMARY KEY,
            request_digest BLOB NOT NULL,
            local_id TEXT NOT NULL,
            qrz_sync_state INTEGER NOT NULL,
            lotw_sync_state INTEGER NOT NULL,
            qrz_logid TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_qso_create_operations_local_id ON qso_create_operations (local_id);

        CREATE TABLE IF NOT EXISTS qso_upload_claims (
            local_id TEXT NOT NULL, provider INTEGER NOT NULL, revision TEXT NOT NULL,
            attempted_qso BLOB NOT NULL, attempted_at_seconds INTEGER NOT NULL,
            attempted_at_nanos INTEGER NOT NULL, create_operation_id TEXT,
            PRIMARY KEY (local_id, provider)
        );
        CREATE TABLE IF NOT EXISTS qso_upload_reconciliations (
            revision TEXT NOT NULL, local_id TEXT NOT NULL, provider INTEGER NOT NULL,
            action INTEGER NOT NULL, qrz_logid TEXT, resolved_at_seconds INTEGER NOT NULL,
            resolved_at_nanos INTEGER NOT NULL, PRIMARY KEY (revision, provider)
        );
        CREATE TABLE IF NOT EXISTS qso_qrz_delete_attempts (
            local_id TEXT PRIMARY KEY NOT NULL, qrz_logid TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS sync_metadata (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            qrz_qso_count INTEGER NOT NULL DEFAULT 0,
            last_sync_ms INTEGER,
            qrz_logbook_owner TEXT,
            lotw_last_sync_ms INTEGER,
            lotw_last_qsl TEXT
        );

        INSERT OR IGNORE INTO sync_metadata (id, qrz_qso_count) VALUES (1, 0);

        CREATE TABLE IF NOT EXISTS lookup_snapshots (
            callsign TEXT PRIMARY KEY NOT NULL,
            result BLOB NOT NULL,
            stored_at_ms INTEGER NOT NULL,
            expires_at_ms INTEGER
        );
        """;

    private readonly Lock _lock = new();
    private readonly SqliteConnection _connection;
    private bool _disposed;

    internal SqliteStorage(SqliteConnection connection)
    {
        _connection = connection;
    }

    /// <inheritdoc />
    public string BackendName => "sqlite";

    /// <inheritdoc />
    public ILogbookStore Logbook => this;

    /// <inheritdoc />
    public ILookupSnapshotStore LookupSnapshots => this;

    // ──────────────────────────────────────────────
    //  ILogbookStore
    // ──────────────────────────────────────────────

    /// <inheritdoc />
    public ValueTask InsertQsoAsync(QsoRecord qso)
    {
        ArgumentNullException.ThrowIfNull(qso);

        lock (_lock)
        {
            ThrowIfDisposed();
            try
            {
                using var cmd = _connection.CreateCommand();
                cmd.CommandText =
                    """
                    INSERT INTO qsos (local_id, qrz_logid, qrz_bookid, station_callsign, worked_callsign,
                        utc_timestamp_ms, band, mode, contest_id, created_at_ms, updated_at_ms, sync_status, record,
                        deleted_at_ms, pending_remote_delete, external_identity, import_fingerprint, activation_session_id)
                    VALUES ($local_id, $qrz_logid, $qrz_bookid, $station_callsign, $worked_callsign,
                        $utc_timestamp_ms, $band, $mode, $contest_id, $created_at_ms, $updated_at_ms, $sync_status, $record,
                        $deleted_at_ms, $pending_remote_delete, $external_identity, $import_fingerprint, $activation_session_id)
                    """;
                BindQsoParameters(cmd, qso);
                ExecuteQsoWrite(cmd);
            }
            catch (SqliteException ex) when (ex.SqliteExtendedErrorCode is 1555 or 2067) // SQLITE_CONSTRAINT_PRIMARYKEY / UNIQUE
            {
                throw StorageException.Duplicate("QsoRecord", qso.LocalId);
            }
            catch (SqliteException ex) when (ex.SqliteErrorCode == 19) // other SQLITE_CONSTRAINT (NOT NULL, CHECK, FK)
            {
                throw StorageException.Backend($"Constraint violation inserting QsoRecord {qso.LocalId}: {ex.Message}");
            }
        }

        return default;
    }

    /// <inheritdoc />
    public ValueTask<bool> UpdateQsoAsync(QsoRecord qso)
    {
        ArgumentNullException.ThrowIfNull(qso);

        lock (_lock)
        {
            ThrowIfDisposed();
            return new ValueTask<bool>(UpdateQsoCore(qso));
        }
    }

    /// <inheritdoc />
    public ValueTask<bool> UpdateQsoIfUnchangedAsync(QsoRecord expected, QsoRecord replacement)
    {
        ArgumentNullException.ThrowIfNull(expected);
        ArgumentNullException.ThrowIfNull(replacement);
        if (!string.Equals(expected.LocalId, replacement.LocalId, StringComparison.Ordinal))
        {
            throw new ArgumentException("Expected and replacement QSO IDs must match.", nameof(replacement));
        }

        lock (_lock)
        {
            ThrowIfDisposed();
            using var select = _connection.CreateCommand();
            select.CommandText = "SELECT record FROM qsos WHERE local_id = $local_id";
            select.Parameters.AddWithValue("$local_id", expected.LocalId);
            var payload = select.ExecuteScalar() as byte[];
            if (payload is null || !QsoRecordEquality.AreEqual(DecodeQso(payload), expected))
            {
                return new ValueTask<bool>(false);
            }

            // Compare the original bytes atomically so another connection cannot
            // change the record between the semantic check and the update.
            return new ValueTask<bool>(UpdateQsoCore(replacement, payload));
        }
    }

    /// <inheritdoc />
    public ValueTask<bool> UpdateQsoFromQrzIfUnchangedAsync(QsoRecord expected, QsoRecord replacement)
    {
        ArgumentNullException.ThrowIfNull(expected);
        ArgumentNullException.ThrowIfNull(replacement);
        if (!string.Equals(expected.LocalId, replacement.LocalId, StringComparison.Ordinal))
        {
            throw new ArgumentException("Expected and replacement QSO IDs must match.", nameof(replacement));
        }
        lock (_lock)
        {
            ThrowIfDisposed();
            using var transaction = _connection.BeginTransaction(deferred: false);
            using var select = _connection.CreateCommand();
            select.Transaction = transaction;
            select.CommandText = "SELECT record FROM qsos WHERE local_id = $local_id";
            select.Parameters.AddWithValue("$local_id", expected.LocalId);
            var payload = select.ExecuteScalar() as byte[];
            if (payload is null || !QsoRecordEquality.AreEqual(DecodeQso(payload), expected) ||
                GetUploadClaimCore(expected.LocalId, CreateSyncProvider.Qrz, transaction) is not null)
            {
                return ValueTask.FromResult(false);
            }
            EnsureQrzLogidAvailableCore(expected.LocalId, CreateSyncProvider.Qrz, replacement.QrzLogid, transaction);
            var updated = UpdateQsoCore(replacement, payload, transaction);
            transaction.Commit();
            return ValueTask.FromResult(updated);
        }
    }

    /// <inheritdoc />
    public ValueTask<QsoRecord?> UpdateQrzSyncMetadataAsync(
        string localId,
        Timestamp? expectedUpdatedAt,
        string qrzLogid)
        => PatchQrzSyncMetadata(localId, expectedUpdatedAt, qrzLogid, null);

    private ValueTask<QsoRecord?> PatchQrzSyncMetadata(
        string localId,
        Timestamp? expectedUpdatedAt,
        string qrzLogid,
        Action? afterRead)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);
        ArgumentException.ThrowIfNullOrWhiteSpace(qrzLogid);

        lock (_lock)
        {
            ThrowIfDisposed();
            for (var attempt = 0; attempt < 16; attempt++)
            {
                using var select = _connection.CreateCommand();
                select.CommandText = "SELECT record FROM qsos WHERE local_id = $local_id";
                select.Parameters.AddWithValue("$local_id", localId.Trim());
                var payload = select.ExecuteScalar() as byte[];
                if (payload is null)
                {
                    return new ValueTask<QsoRecord?>((QsoRecord?)null);
                }

                var stored = DecodeQso(payload);
                afterRead?.Invoke();
                afterRead = null;
                var unchangedSinceUploadStarted = Equals(stored.UpdatedAt, expectedUpdatedAt);
                stored.QrzLogid = qrzLogid;
                if (stored.DeletedAt is not null)
                {
                    if (stored.SyncStatus != SyncStatus.Conflict)
                    {
                        stored.SyncStatus = SyncStatus.Modified;
                    }
                }
                else if (unchangedSinceUploadStarted)
                {
                    stored.SyncStatus = SyncStatus.Synced;
                }
                else if (stored.SyncStatus != SyncStatus.Conflict)
                {
                    stored.SyncStatus = SyncStatus.Modified;
                }

                if (UpdateQsoCore(stored, payload))
                {
                    return new ValueTask<QsoRecord?>(stored);
                }
            }

            throw StorageException.Backend("QSO changed repeatedly while updating QRZ metadata");
        }
    }

    /// <inheritdoc />
    public ValueTask<bool> DeleteQsoAsync(string localId)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);

        lock (_lock)
        {
            ThrowIfDisposed();
            using var transaction = _connection.BeginTransaction(deferred: false);
            using (var check = _connection.CreateCommand())
            {
                check.Transaction = transaction;
                check.CommandText = "SELECT EXISTS(SELECT 1 FROM qso_upload_claims WHERE local_id = $local_id UNION ALL SELECT 1 FROM qso_qrz_delete_attempts WHERE local_id = $local_id)";
                check.Parameters.AddWithValue("$local_id", localId.Trim());
                if (Convert.ToInt64(check.ExecuteScalar(), CultureInfo.InvariantCulture) != 0)
                {
                    throw new InvalidOperationException("Resolve the QSO's pending uploads before deleting it.");
                }
            }
            using var cmd = _connection.CreateCommand();
            cmd.Transaction = transaction;
            cmd.CommandText = "DELETE FROM qsos WHERE local_id = $local_id";
            cmd.Parameters.AddWithValue("$local_id", localId.Trim());
            var rows = cmd.ExecuteNonQuery();
            if (rows > 0)
            {
                using var scrub = _connection.CreateCommand();
                scrub.Transaction = transaction;
                scrub.CommandText = "UPDATE qso_upload_reconciliations SET qrz_logid = NULL WHERE local_id = $local_id";
                scrub.Parameters.AddWithValue("$local_id", localId.Trim());
                scrub.ExecuteNonQuery();
            }
            transaction.Commit();
            return new ValueTask<bool>(rows > 0);
        }
    }

    /// <inheritdoc />
    public ValueTask<bool> SoftDeleteQsoAsync(string localId, DateTimeOffset deletedAt, bool pendingRemoteDelete)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);

        lock (_lock)
        {
            ThrowIfDisposed();
            return new ValueTask<bool>(PatchDeletionCore(localId.Trim(), Timestamp.FromDateTimeOffset(deletedAt), pendingRemoteDelete));
        }
    }

    /// <inheritdoc />
    public async ValueTask<bool> RestoreQsoAsync(string localId)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);

        using var guard = await TryAcquireUploadGuardAsync(localId.Trim(), CreateSyncProvider.Qrz).ConfigureAwait(false)
            ?? throw new InvalidOperationException("QRZ sync is in progress. Wait before restoring this QSO.");

        lock (_lock)
        {
            ThrowIfDisposed();
            if (GetQrzDeleteAttemptCore(localId.Trim(), null) is not null)
            {
                throw new InvalidOperationException("QRZ deletion status is unknown. Retry QRZ sync before restoring this QSO.");
            }
            return PatchDeletionCore(localId.Trim(), null, false);
        }
    }

    private bool PatchDeletionCore(string localId, Timestamp? deletedAt, bool pendingRemoteDelete, Action? afterRead = null)
    {
        for (var attempt = 0; attempt < 16; attempt++)
        {
            using var select = _connection.CreateCommand();
            select.CommandText = "SELECT record FROM qsos WHERE local_id = $local_id";
            select.Parameters.AddWithValue("$local_id", localId);
            if (select.ExecuteScalar() is not byte[] payload)
            {
                return false;
            }
            var existing = DecodeQso(payload);
            afterRead?.Invoke();
            afterRead = null;
            if (GetQrzDeleteAttemptCore(localId, null) is not null)
            {
                throw new InvalidOperationException("QRZ deletion status is unknown. Retry QRZ sync before changing this QSO.");
            }
            if (deletedAt is null)
            {
                var demote = existing.DeletedAt is not null && string.IsNullOrWhiteSpace(existing.QrzLogid) &&
                    existing.SyncStatus == SyncStatus.Synced;
                existing.DeletedAt = null;
                existing.PendingRemoteDelete = false;
                if (demote)
                {
                    existing.SyncStatus = SyncStatus.LocalOnly;
                    existing.UpdatedAt = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow);
                }
            }
            else
            {
                existing.DeletedAt ??= deletedAt;
                existing.PendingRemoteDelete |= pendingRemoteDelete;
            }
            if (UpdateQsoCore(existing, payload))
            {
                return true;
            }
        }
        throw StorageException.Backend("QSO changed repeatedly while updating deletion state");
    }

    /// <inheritdoc />
    public ValueTask<QsoRecord?> GetQsoAsync(string localId)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);

        lock (_lock)
        {
            ThrowIfDisposed();
            using var cmd = _connection.CreateCommand();
            cmd.CommandText = "SELECT record FROM qsos WHERE local_id = $local_id";
            cmd.Parameters.AddWithValue("$local_id", localId.Trim());
            using var reader = cmd.ExecuteReader();
            if (reader.Read())
            {
                var blob = (byte[])reader["record"];
                return new ValueTask<QsoRecord?>(DecodeQso(blob));
            }

            return new ValueTask<QsoRecord?>((QsoRecord?)null);
        }
    }

    /// <inheritdoc />
    public ValueTask<IReadOnlyList<QsoRecord>> ListQsosAsync(QsoListQuery query)
    {
        ArgumentNullException.ThrowIfNull(query);

        lock (_lock)
        {
            ThrowIfDisposed();
            using var cmd = _connection.CreateCommand();
            var whereClauses = new List<string>();

            switch (query.DeletedFilter)
            {
                case DeletedRecordsFilter.ActiveOnly:
                    whereClauses.Add("deleted_at_ms IS NULL");
                    break;
                case DeletedRecordsFilter.DeletedOnly:
                    whereClauses.Add("deleted_at_ms IS NOT NULL");
                    break;
                case DeletedRecordsFilter.All:
                    break;
            }

            if (query.After is { } after)
            {
                whereClauses.Add("utc_timestamp_ms >= $after");
                cmd.Parameters.AddWithValue("$after", after.ToUnixTimeMilliseconds());
            }

            if (query.Before is { } before)
            {
                whereClauses.Add("utc_timestamp_ms <= $before");
                cmd.Parameters.AddWithValue("$before", before.ToUnixTimeMilliseconds());
            }

            if (!string.IsNullOrWhiteSpace(query.CallsignFilter))
            {
                whereClauses.Add(
                    "(UPPER(station_callsign) LIKE $callsign_filter OR UPPER(worked_callsign) LIKE $callsign_filter)");
                cmd.Parameters.AddWithValue(
                    "$callsign_filter",
                    "%" + query.CallsignFilter.Trim().ToUpperInvariant() + "%");
            }

            if (query.BandFilter is { } band)
            {
                whereClauses.Add("band = $band");
                cmd.Parameters.AddWithValue("$band", (int)band);
            }

            if (query.ModeFilter is { } mode)
            {
                whereClauses.Add("mode = $mode");
                cmd.Parameters.AddWithValue("$mode", (int)mode);
            }

            if (query.ActivationSessionId is { } sessionId)
            {
                whereClauses.Add("activation_session_id = $activation_session_id");
                cmd.Parameters.AddWithValue("$activation_session_id", sessionId);
            }

            if (!string.IsNullOrWhiteSpace(query.ContestId))
            {
                whereClauses.Add("contest_id = $contest_id COLLATE NOCASE");
                cmd.Parameters.AddWithValue("$contest_id", query.ContestId.Trim());
            }

            var orderDirection = query.Sort == QsoSortOrder.OldestFirst ? "ASC" : "DESC";
            var whereClause = whereClauses.Count > 0
                ? "WHERE " + string.Join(" AND ", whereClauses)
                : string.Empty;

            var sql = $"SELECT record FROM qsos {whereClause} ORDER BY utc_timestamp_ms {orderDirection}, local_id {orderDirection}";

            if (query.Limit is { } limit)
            {
                sql += string.Create(CultureInfo.InvariantCulture, $" LIMIT {limit}");
            }

            if (query.Offset > 0)
            {
                if (query.Limit is null)
                {
                    sql += " LIMIT -1";
                }

                sql += string.Create(CultureInfo.InvariantCulture, $" OFFSET {query.Offset}");
            }


#pragma warning disable CA2100 // SQL is built from controlled enum/int values, all user input is parameterized
            cmd.CommandText = sql;
#pragma warning restore CA2100
            using var reader = cmd.ExecuteReader();
            var results = new List<QsoRecord>();
            while (reader.Read())
            {
                var blob = (byte[])reader["record"];
                results.Add(DecodeQso(blob));
            }

            IReadOnlyList<QsoRecord> readOnly = results;
            return new ValueTask<IReadOnlyList<QsoRecord>>(readOnly);
        }
    }

    /// <inheritdoc />
    public ValueTask<QsoHistoryPage> ListQsoHistoryAsync(string workedCallsign, int limit)
    {
        ArgumentNullException.ThrowIfNull(workedCallsign);

        var normalized = workedCallsign.Trim();
        if (normalized.Length == 0)
        {
            return new ValueTask<QsoHistoryPage>(QsoHistoryPage.Empty);
        }

        var upper = normalized.ToUpperInvariant();

        lock (_lock)
        {
            ThrowIfDisposed();

            int total;
            using (var countCmd = _connection.CreateCommand())
            {
                countCmd.CommandText =
                    "SELECT COUNT(*) FROM qsos WHERE deleted_at_ms IS NULL AND UPPER(worked_callsign) = $worked";
                countCmd.Parameters.AddWithValue("$worked", upper);
                total = Convert.ToInt32(countCmd.ExecuteScalar() ?? 0, CultureInfo.InvariantCulture);
            }

            if (limit <= 0 || total == 0)
            {
                return new ValueTask<QsoHistoryPage>(new QsoHistoryPage(Array.Empty<QsoRecord>(), total));
            }

            using var cmd = _connection.CreateCommand();
#pragma warning disable CA2100 // SQL is built from controlled int limit value, all user input is parameterized
            cmd.CommandText = string.Create(
                CultureInfo.InvariantCulture,
                $"SELECT record FROM qsos WHERE deleted_at_ms IS NULL AND UPPER(worked_callsign) = $worked ORDER BY utc_timestamp_ms DESC, local_id DESC LIMIT {limit}");
#pragma warning restore CA2100
            cmd.Parameters.AddWithValue("$worked", upper);

            var entries = new List<QsoRecord>();
            using var reader = cmd.ExecuteReader();
            while (reader.Read())
            {
                var blob = (byte[])reader["record"];
                entries.Add(DecodeQso(blob));
            }

            return new ValueTask<QsoHistoryPage>(new QsoHistoryPage(entries, total));
        }
    }

    /// <inheritdoc />
    public ValueTask<int> PurgeDeletedQsosAsync(IReadOnlyList<string>? localIds, DateTimeOffset? olderThan)
    {
        lock (_lock)
        {
            ThrowIfDisposed();

            if (localIds is { Count: 0 })
            {
                return new ValueTask<int>(0);
            }

            using var transaction = _connection.BeginTransaction(deferred: false);
            var totalDeleted = 0;

            if (localIds is not null)
            {
                const int chunkSize = 500;
                for (var i = 0; i < localIds.Count; i += chunkSize)
                {
                    var chunk = localIds.Skip(i).Take(chunkSize).ToList();
                    totalDeleted += ExecutePurgeChunk(chunk, olderThan, transaction);
                }
            }
            else
            {
                totalDeleted = ExecutePurgeChunk(null, olderThan, transaction);
            }

            transaction.Commit();
            return new ValueTask<int>(totalDeleted);
        }
    }

    /// <inheritdoc />
    public ValueTask<LogbookCounts> GetCountsAsync()
    {
        lock (_lock)
        {
            ThrowIfDisposed();
            using var totalCmd = _connection.CreateCommand();
            totalCmd.CommandText = "SELECT COUNT(*) FROM qsos WHERE deleted_at_ms IS NULL";
            var total = Convert.ToInt32(totalCmd.ExecuteScalar(), CultureInfo.InvariantCulture);

            using var pendingCmd = _connection.CreateCommand();
            pendingCmd.CommandText = "SELECT COUNT(*) FROM qsos WHERE sync_status != $synced AND deleted_at_ms IS NULL";
            pendingCmd.Parameters.AddWithValue("$synced", (int)SyncStatus.Synced);
            var pending = Convert.ToInt32(pendingCmd.ExecuteScalar(), CultureInfo.InvariantCulture);

            return new ValueTask<LogbookCounts>(new LogbookCounts(total, pending));
        }
    }

    /// <inheritdoc />
    public ValueTask<SyncMetadata> GetSyncMetadataAsync()
    {
        lock (_lock)
        {
            ThrowIfDisposed();
            using var cmd = _connection.CreateCommand();
            cmd.CommandText = "SELECT qrz_qso_count, last_sync_ms, qrz_logbook_owner, lotw_last_sync_ms, lotw_last_qsl FROM sync_metadata WHERE id = 1";
            using var reader = cmd.ExecuteReader();
            if (reader.Read())
            {
                var qrzQsoCount = reader.GetInt32(0);
                var lastSyncMs = reader.IsDBNull(1) ? (long?)null : reader.GetInt64(1);
                var owner = reader.IsDBNull(2) ? null : reader.GetString(2);
                var lotwLastSyncMs = reader.IsDBNull(3) ? (long?)null : reader.GetInt64(3);
                var lotwLastQsl = reader.IsDBNull(4) ? null : reader.GetString(4);

                return new ValueTask<SyncMetadata>(new SyncMetadata
                {
                    QrzQsoCount = qrzQsoCount,
                    LastSync = lastSyncMs is { } ms ? DateTimeOffset.FromUnixTimeMilliseconds(ms) : null,
                    QrzLogbookOwner = owner,
                    LotwLastSync = lotwLastSyncMs is { } lotwMs ? DateTimeOffset.FromUnixTimeMilliseconds(lotwMs) : null,
                    LotwLastQsl = lotwLastQsl,
                });
            }

            return new ValueTask<SyncMetadata>(new SyncMetadata());
        }
    }

    /// <inheritdoc />
    public ValueTask UpdateProviderMetadataAsync(CreateSyncProvider provider, SyncMetadata metadata)
    {
        ArgumentNullException.ThrowIfNull(metadata);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var cmd = _connection.CreateCommand();
            switch (provider)
            {
                case CreateSyncProvider.Qrz:
                    cmd.CommandText =
                        """
                        INSERT INTO sync_metadata (id, qrz_qso_count, last_sync_ms, qrz_logbook_owner)
                        VALUES (1, $count, $time, $owner) ON CONFLICT(id) DO UPDATE SET
                            qrz_qso_count = excluded.qrz_qso_count, last_sync_ms = excluded.last_sync_ms,
                            qrz_logbook_owner = excluded.qrz_logbook_owner
                        """;
                    cmd.Parameters.AddWithValue("$count", metadata.QrzQsoCount);
                    cmd.Parameters.AddWithValue("$time", metadata.LastSync is { } lastSync ? (object)lastSync.ToUnixTimeMilliseconds() : DBNull.Value);
                    cmd.Parameters.AddWithValue("$owner", (object?)metadata.QrzLogbookOwner ?? DBNull.Value);
                    break;
                case CreateSyncProvider.Lotw:
                    cmd.CommandText =
                        """
                        INSERT INTO sync_metadata (id, lotw_last_sync_ms, lotw_last_qsl)
                        VALUES (1, $time, $qsl) ON CONFLICT(id) DO UPDATE SET
                            lotw_last_sync_ms = excluded.lotw_last_sync_ms, lotw_last_qsl = excluded.lotw_last_qsl
                        """;
                    cmd.Parameters.AddWithValue("$time", metadata.LotwLastSync is { } lastLotw ? (object)lastLotw.ToUnixTimeMilliseconds() : DBNull.Value);
                    cmd.Parameters.AddWithValue("$qsl", (object?)metadata.LotwLastQsl ?? DBNull.Value);
                    break;
                default:
                    throw new ArgumentOutOfRangeException(nameof(provider));
            }
            cmd.ExecuteNonQuery();
        }
        return default;
    }

    /// <inheritdoc />
    public ValueTask UpsertSyncMetadataAsync(SyncMetadata metadata)
    {
        ArgumentNullException.ThrowIfNull(metadata);

        lock (_lock)
        {
            ThrowIfDisposed();
            using var cmd = _connection.CreateCommand();
            cmd.CommandText =
                """
                INSERT INTO sync_metadata (
                    id, qrz_qso_count, last_sync_ms, qrz_logbook_owner,
                    lotw_last_sync_ms, lotw_last_qsl)
                VALUES (
                    1, $qrz_qso_count, $last_sync_ms, $qrz_logbook_owner,
                    $lotw_last_sync_ms, $lotw_last_qsl)
                ON CONFLICT(id) DO UPDATE SET
                    qrz_qso_count = excluded.qrz_qso_count,
                    last_sync_ms = excluded.last_sync_ms,
                    qrz_logbook_owner = excluded.qrz_logbook_owner,
                    lotw_last_sync_ms = excluded.lotw_last_sync_ms,
                    lotw_last_qsl = excluded.lotw_last_qsl
                """;
            cmd.Parameters.AddWithValue("$qrz_qso_count", metadata.QrzQsoCount);
            cmd.Parameters.AddWithValue("$last_sync_ms",
                metadata.LastSync is { } lastSync ? (object)lastSync.ToUnixTimeMilliseconds() : DBNull.Value);
            cmd.Parameters.AddWithValue("$qrz_logbook_owner",
                metadata.QrzLogbookOwner is { } owner ? (object)owner : DBNull.Value);
            cmd.Parameters.AddWithValue("$lotw_last_sync_ms",
                metadata.LotwLastSync is { } lotwLastSync ? (object)lotwLastSync.ToUnixTimeMilliseconds() : DBNull.Value);
            cmd.Parameters.AddWithValue("$lotw_last_qsl",
                metadata.LotwLastQsl is { } lotwLastQsl ? (object)lotwLastQsl : DBNull.Value);
            cmd.ExecuteNonQuery();

        }

        return default;
    }

    // ──────────────────────────────────────────────
    //  ILookupSnapshotStore
    // ──────────────────────────────────────────────

    /// <inheritdoc />
    public ValueTask<LookupSnapshot?> GetAsync(string callsign)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(callsign);

        var key = NormalizeCallsign(callsign);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var cmd = _connection.CreateCommand();
            cmd.CommandText = "SELECT callsign, result, stored_at_ms, expires_at_ms FROM lookup_snapshots WHERE callsign = $callsign";
            cmd.Parameters.AddWithValue("$callsign", key);
            using var reader = cmd.ExecuteReader();
            if (reader.Read())
            {
                return new ValueTask<LookupSnapshot?>(ReadLookupSnapshot(reader));
            }

            return new ValueTask<LookupSnapshot?>((LookupSnapshot?)null);
        }
    }

    /// <inheritdoc />
    public ValueTask UpsertAsync(LookupSnapshot snapshot)
    {
        ArgumentNullException.ThrowIfNull(snapshot);

        var key = NormalizeCallsign(snapshot.Callsign);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var cmd = _connection.CreateCommand();
            cmd.CommandText =
                """
                INSERT INTO lookup_snapshots (callsign, result, stored_at_ms, expires_at_ms)
                VALUES ($callsign, $result, $stored_at_ms, $expires_at_ms)
                ON CONFLICT(callsign) DO UPDATE SET
                    result = excluded.result,
                    stored_at_ms = excluded.stored_at_ms,
                    expires_at_ms = excluded.expires_at_ms
                """;
            cmd.Parameters.AddWithValue("$callsign", key);
            cmd.Parameters.AddWithValue("$result", snapshot.Result.ToByteArray());
            cmd.Parameters.AddWithValue("$stored_at_ms", snapshot.StoredAt.ToUnixTimeMilliseconds());
            cmd.Parameters.AddWithValue("$expires_at_ms",
                snapshot.ExpiresAt is { } expiresAt ? (object)expiresAt.ToUnixTimeMilliseconds() : DBNull.Value);
            cmd.ExecuteNonQuery();
        }

        return default;
    }

    /// <inheritdoc />
    public ValueTask<bool> DeleteAsync(string callsign)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(callsign);

        var key = NormalizeCallsign(callsign);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var cmd = _connection.CreateCommand();
            cmd.CommandText = "DELETE FROM lookup_snapshots WHERE callsign = $callsign";
            cmd.Parameters.AddWithValue("$callsign", key);
            var rows = cmd.ExecuteNonQuery();
            return new ValueTask<bool>(rows > 0);
        }
    }

    // ──────────────────────────────────────────────
    //  IDisposable
    // ──────────────────────────────────────────────

    public void Dispose()
    {
        lock (_lock)
        {
            if (!_disposed)
            {
                _disposed = true;
                _connection.Dispose();
            }
        }
    }

    // ──────────────────────────────────────────────
    //  Internal: initialization
    // ──────────────────────────────────────────────

    internal void RunMigrations()
    {
        lock (_lock)
        {
            using var cmd = _connection.CreateCommand();
            cmd.CommandText = MigrationSql;
            cmd.ExecuteNonQuery();

            using var clearJournalIds = _connection.CreateCommand();
            clearJournalIds.CommandText = "UPDATE qso_create_operations SET qrz_logid = NULL WHERE qrz_logid IS NOT NULL";
            clearJournalIds.ExecuteNonQuery();

            using var identity = _connection.CreateCommand();
            identity.CommandText = "INSERT OR IGNORE INTO qso_logbook_identity (singleton, logbook_id) VALUES (1, $identity)";
            identity.Parameters.AddWithValue("$identity", Guid.NewGuid().ToString());
            identity.ExecuteNonQuery();

            ApplySoftDeleteMigration();
            ApplyImportKeyMigration();
            ApplyActivationMigration();
            ApplyLotwSyncMetadataMigration();
        }
    }

    private void ApplyLotwSyncMetadataMigration()
    {
        if (!HasColumn("sync_metadata", "lotw_last_sync_ms"))
        {
            using var alter = _connection.CreateCommand();
            alter.CommandText = "ALTER TABLE sync_metadata ADD COLUMN lotw_last_sync_ms INTEGER";
            alter.ExecuteNonQuery();
        }

        if (!HasColumn("sync_metadata", "lotw_last_qsl"))
        {
            using var alter = _connection.CreateCommand();
            alter.CommandText = "ALTER TABLE sync_metadata ADD COLUMN lotw_last_qsl TEXT";
            alter.ExecuteNonQuery();
        }
    }

    private void ApplySoftDeleteMigration()
    {
        if (!HasColumn("qsos", "deleted_at_ms"))
        {
            using var alter = _connection.CreateCommand();
            alter.CommandText = "ALTER TABLE qsos ADD COLUMN deleted_at_ms INTEGER";
            alter.ExecuteNonQuery();
        }

        if (!HasColumn("qsos", "pending_remote_delete"))
        {
            using var alter = _connection.CreateCommand();
            alter.CommandText = "ALTER TABLE qsos ADD COLUMN pending_remote_delete INTEGER NOT NULL DEFAULT 0";
            alter.ExecuteNonQuery();
        }

        using var index = _connection.CreateCommand();
        index.CommandText = "CREATE INDEX IF NOT EXISTS idx_qsos_deleted_at_ms ON qsos (deleted_at_ms)";
        index.ExecuteNonQuery();
    }

    private bool HasColumn(string table, string column, SqliteTransaction? transaction = null)
    {
        using var cmd = _connection.CreateCommand();
        cmd.Transaction = transaction;
        cmd.CommandText = "SELECT 1 FROM pragma_table_info($table) WHERE name = $column LIMIT 1";
        cmd.Parameters.AddWithValue("$table", table);
        cmd.Parameters.AddWithValue("$column", column);
        using var reader = cmd.ExecuteReader();
        return reader.Read();
    }

    internal void ConfigurePragmas(TimeSpan busyTimeout)
    {
        lock (_lock)
        {
            ExecutePragma("journal_mode", "WAL");
            ExecutePragma("foreign_keys", "ON");
            ExecutePragma("busy_timeout", ((int)busyTimeout.TotalMilliseconds).ToString(CultureInfo.InvariantCulture));
        }
    }

    // ──────────────────────────────────────────────
    //  Helpers
    // ──────────────────────────────────────────────

    private static string NormalizeCallsign(string callsign) => callsign.Trim().ToUpperInvariant();

    private static long? TimestampToMs(Timestamp? ts)
    {
        if (ts is null || (ts.Seconds == 0 && ts.Nanos == 0))
        {
            return null;
        }

        return (ts.Seconds * 1000) + (ts.Nanos / 1_000_000);
    }

    private static string? NullIfEmpty(string? value)
        => string.IsNullOrEmpty(value) ? null : value;

    private static void BindQsoParameters(SqliteCommand cmd, QsoRecord qso)
    {
        cmd.Parameters.AddWithValue("$local_id", qso.LocalId);
        cmd.Parameters.AddWithValue("$qrz_logid", (object?)NullIfEmpty(qso.QrzLogid) ?? DBNull.Value);
        cmd.Parameters.AddWithValue("$qrz_bookid", (object?)NullIfEmpty(qso.QrzBookid) ?? DBNull.Value);
        cmd.Parameters.AddWithValue("$station_callsign", qso.StationCallsign);
        cmd.Parameters.AddWithValue("$worked_callsign", qso.WorkedCallsign);
        cmd.Parameters.AddWithValue("$utc_timestamp_ms", NullableMsToDbValue(TimestampToMs(qso.UtcTimestamp)));
        cmd.Parameters.AddWithValue("$band", (int)qso.Band);
        cmd.Parameters.AddWithValue("$mode", (int)qso.Mode);
        cmd.Parameters.AddWithValue("$contest_id", (object?)NullIfEmpty(qso.ContestId) ?? DBNull.Value);
        cmd.Parameters.AddWithValue("$activation_session_id", qso.HasActivationSessionId ? qso.ActivationSessionId : DBNull.Value);
        cmd.Parameters.AddWithValue("$created_at_ms", NullableMsToDbValue(TimestampToMs(qso.CreatedAt)));
        cmd.Parameters.AddWithValue("$updated_at_ms", NullableMsToDbValue(TimestampToMs(qso.UpdatedAt)));
        cmd.Parameters.AddWithValue("$sync_status", (int)qso.SyncStatus);
        cmd.Parameters.AddWithValue("$record", qso.ToByteArray());
        cmd.Parameters.AddWithValue("$deleted_at_ms", NullableMsToDbValue(TimestampToMs(qso.DeletedAt)));
        cmd.Parameters.AddWithValue("$pending_remote_delete", qso.PendingRemoteDelete ? 1 : 0);
        BindImportKeys(cmd, qso);
    }

    private bool UpdateQsoCore(QsoRecord qso, byte[]? expectedRecord = null, SqliteTransaction? transaction = null,
        bool allowQrzDeleteAttempt = false)
    {
        using var cmd = _connection.CreateCommand();
        cmd.Transaction = transaction;
        cmd.CommandText =
            """
            UPDATE qsos SET
                qrz_logid = $qrz_logid,
                qrz_bookid = $qrz_bookid,
                station_callsign = $station_callsign,
                worked_callsign = $worked_callsign,
                utc_timestamp_ms = $utc_timestamp_ms,
                band = $band,
                mode = $mode,
                contest_id = $contest_id,
                created_at_ms = $created_at_ms,
                updated_at_ms = $updated_at_ms,
                sync_status = $sync_status,
                record = $record,
                deleted_at_ms = $deleted_at_ms,
                pending_remote_delete = $pending_remote_delete,
                external_identity = $external_identity,
                import_fingerprint = $import_fingerprint,
                activation_session_id = $activation_session_id
            WHERE local_id = $local_id
            """;
        if (expectedRecord is not null)
        {
            cmd.CommandText += " AND record = $expected_record";
            cmd.Parameters.AddWithValue("$expected_record", expectedRecord);
        }
        if (!allowQrzDeleteAttempt)
        {
            cmd.CommandText += " AND NOT EXISTS (SELECT 1 FROM qso_qrz_delete_attempts WHERE local_id = $local_id)";
        }

        BindQsoParameters(cmd, qso);
        return ExecuteQsoWrite(cmd) > 0;
    }

    private QsoRecord? GetQsoCore(string localId)
    {
        using var cmd = _connection.CreateCommand();
        cmd.CommandText = "SELECT record FROM qsos WHERE local_id = $local_id";
        cmd.Parameters.AddWithValue("$local_id", localId);
        return cmd.ExecuteScalar() is byte[] payload ? DecodeQso(payload) : null;
    }

    private static object NullableMsToDbValue(long? value)
        => value.HasValue ? value.Value : DBNull.Value;

    private static LookupSnapshot ReadLookupSnapshot(SqliteDataReader reader)
    {
        var storedCallsign = reader.GetString(0);
        var resultBlob = (byte[])reader["result"];
        var storedAtMs = reader.GetInt64(2);
        var expiresAtMs = reader.IsDBNull(3) ? (long?)null : reader.GetInt64(3);

        return new LookupSnapshot
        {
            Callsign = storedCallsign,
            Result = LookupResult.Parser.ParseFrom(resultBlob),
            StoredAt = DateTimeOffset.FromUnixTimeMilliseconds(storedAtMs),
            ExpiresAt = expiresAtMs is { } ms ? DateTimeOffset.FromUnixTimeMilliseconds(ms) : null,
        };
    }

    private void ExecutePragma(string pragma, string value)
    {
        using var cmd = _connection.CreateCommand();
#pragma warning disable CA2100 // Pragma names and values are compile-time constants from ConfigurePragmas
        cmd.CommandText = $"PRAGMA {pragma} = {value}";
#pragma warning restore CA2100
        cmd.ExecuteNonQuery();
    }

    private int ExecutePurgeChunk(List<string>? localIds, DateTimeOffset? olderThan, SqliteTransaction transaction)
    {
        using var cmd = _connection.CreateCommand();
        cmd.Transaction = transaction;
        var sql = "DELETE FROM qsos WHERE deleted_at_ms IS NOT NULL";

        if (localIds is not null)
        {
            var paramNames = new List<string>(localIds.Count);
            for (var i = 0; i < localIds.Count; i++)
            {
                var paramName = string.Create(CultureInfo.InvariantCulture, $"$id{i}");
                paramNames.Add(paramName);
                cmd.Parameters.AddWithValue(paramName, localIds[i]);
            }

            sql += $" AND local_id IN ({string.Join(", ", paramNames)})";
        }

        if (olderThan is { } cutoff)
        {
            sql += " AND deleted_at_ms <= $older_than_ms";
            cmd.Parameters.AddWithValue("$older_than_ms", cutoff.ToUnixTimeMilliseconds());
        }

#pragma warning disable CA2100 // SQL is built from controlled parameter names, all user input is parameterized
        cmd.CommandText = sql.Replace("DELETE FROM qsos WHERE", "SELECT EXISTS(SELECT 1 FROM qsos WHERE", StringComparison.Ordinal)
            + " AND (EXISTS (SELECT 1 FROM qso_upload_claims WHERE qso_upload_claims.local_id = qsos.local_id) OR EXISTS (SELECT 1 FROM qso_qrz_delete_attempts WHERE qso_qrz_delete_attempts.local_id = qsos.local_id)))";
        if (Convert.ToInt64(cmd.ExecuteScalar(), CultureInfo.InvariantCulture) != 0)
        {
            throw new InvalidOperationException("Resolve the QSO's pending uploads before purging it.");
        }
        cmd.CommandText = sql + " RETURNING local_id";
#pragma warning restore CA2100
        var deleted = new List<string>();
        using (var reader = cmd.ExecuteReader())
        {
            while (reader.Read())
            {
                deleted.Add(reader.GetString(0));
            }
        }
        foreach (var localId in deleted)
        {
            using var scrub = _connection.CreateCommand();
            scrub.Transaction = transaction;
            scrub.CommandText = "UPDATE qso_upload_reconciliations SET qrz_logid = NULL WHERE local_id = $local_id";
            scrub.Parameters.AddWithValue("$local_id", localId);
            scrub.ExecuteNonQuery();
        }
        return deleted.Count;
    }

    private void ThrowIfDisposed()
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
    }
    /// <inheritdoc />
    public ValueTask<string> GetLogbookIdentityAsync()
    {
        lock (_lock)
        {
            ThrowIfDisposed();
            return ValueTask.FromResult(GetIdentityCore(null));
        }
    }

    /// <inheritdoc />
    public ValueTask<LogQsoOperation?> GetLogQsoOperationAsync(string operationId)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(operationId);
        lock (_lock)
        {
            ThrowIfDisposed();
            return ValueTask.FromResult(GetOperationCore(operationId, null));
        }
    }

    /// <inheritdoc />
    public ValueTask<bool> HasUnresolvedCreateSyncAsync(string localId, CreateSyncProvider provider)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);
        var column = provider switch
        {
            CreateSyncProvider.Qrz => "qrz_sync_state",
            CreateSyncProvider.Lotw => "lotw_sync_state",
            _ => throw new ArgumentOutOfRangeException(nameof(provider)),
        };
        lock (_lock)
        {
            ThrowIfDisposed();
            using var command = _connection.CreateCommand();
#pragma warning disable CA2100 // The column name comes from the enum switch above.
            command.CommandText = $"SELECT EXISTS(SELECT 1 FROM qso_create_operations WHERE local_id = $id AND {column} IN (2, 5))";
#pragma warning restore CA2100
            command.Parameters.AddWithValue("$id", localId);
            return ValueTask.FromResult(Convert.ToInt64(command.ExecuteScalar(), CultureInfo.InvariantCulture) != 0);
        }
    }

    /// <inheritdoc />
    public ValueTask<LogQsoOnceInsertResult> InsertLogQsoOnceAsync(
        string expectedIdentity, string operationId, byte[] requestDigest, QsoRecord proposed,
        int initialQrzState, int initialLotwState)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(expectedIdentity);
        ArgumentException.ThrowIfNullOrWhiteSpace(operationId);
        ArgumentNullException.ThrowIfNull(requestDigest);
        ArgumentNullException.ThrowIfNull(proposed);
        ArgumentException.ThrowIfNullOrEmpty(proposed.LocalId);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var transaction = _connection.BeginTransaction(deferred: false);
            if (!string.Equals(GetIdentityCore(transaction), expectedIdentity, StringComparison.Ordinal))
            {
                throw new LogbookIdentityMismatchException();
            }
            var prior = GetOperationCore(operationId, transaction);
            if (prior is not null)
            {
                if (!prior.RequestDigest.Span.SequenceEqual(requestDigest))
                {
                    throw new LogQsoOperationMismatchException();
                }
                transaction.Commit();
                return ValueTask.FromResult(new LogQsoOnceInsertResult(prior, false));
            }
            using (var insert = _connection.CreateCommand())
            {
                insert.Transaction = transaction;
                insert.CommandText = """
                    INSERT INTO qsos (local_id, qrz_logid, qrz_bookid, station_callsign, worked_callsign,
                        utc_timestamp_ms, band, mode, contest_id, created_at_ms, updated_at_ms, sync_status, record,
                        deleted_at_ms, pending_remote_delete, external_identity, import_fingerprint, activation_session_id)
                    VALUES ($local_id, $qrz_logid, $qrz_bookid, $station_callsign, $worked_callsign,
                        $utc_timestamp_ms, $band, $mode, $contest_id, $created_at_ms, $updated_at_ms, $sync_status, $record,
                        $deleted_at_ms, $pending_remote_delete, $external_identity, $import_fingerprint, $activation_session_id)
                    """;
                BindQsoParameters(insert, proposed);
                ExecuteQsoWrite(insert);
            }
            using (var journal = _connection.CreateCommand())
            {
                journal.Transaction = transaction;
                journal.CommandText = """
                    INSERT INTO qso_create_operations (operation_id, request_digest, local_id, qrz_sync_state, lotw_sync_state)
                    VALUES ($operation, $digest, $local, $qrz, $lotw)
                    """;
                journal.Parameters.AddWithValue("$operation", operationId);
                journal.Parameters.AddWithValue("$digest", requestDigest);
                journal.Parameters.AddWithValue("$local", proposed.LocalId);
                journal.Parameters.AddWithValue("$qrz", initialQrzState);
                journal.Parameters.AddWithValue("$lotw", initialLotwState);
                journal.ExecuteNonQuery();
            }
            if (initialQrzState is 2 or 5)
            {
                InsertUploadClaimCore(proposed, CreateSyncProvider.Qrz, operationId, operationId, transaction);
            }
            if (initialLotwState is 2 or 5)
            {
                InsertUploadClaimCore(proposed, CreateSyncProvider.Lotw, operationId, operationId, transaction);
            }
            transaction.Commit();
            return ValueTask.FromResult(new LogQsoOnceInsertResult(
                new LogQsoOperation((byte[])requestDigest.Clone(), proposed.LocalId, initialQrzState,
                    initialLotwState, null, proposed.Clone()), true));
        }
    }

    /// <inheritdoc />
    public ValueTask<LogQsoOperation> RejectLogQsoOnceAsync(
        string expectedIdentity, string operationId, byte[] requestDigest)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(expectedIdentity);
        ArgumentException.ThrowIfNullOrWhiteSpace(operationId);
        ArgumentNullException.ThrowIfNull(requestDigest);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var transaction = _connection.BeginTransaction(deferred: false);
            if (!string.Equals(GetIdentityCore(transaction), expectedIdentity, StringComparison.Ordinal))
            {
                throw new LogbookIdentityMismatchException();
            }
            var operation = GetOperationCore(operationId, transaction);
            if (operation is not null)
            {
                if (!operation.RequestDigest.Span.SequenceEqual(requestDigest))
                {
                    throw new LogQsoOperationMismatchException();
                }
            }
            else
            {
                using var command = _connection.CreateCommand();
                command.Transaction = transaction;
                command.CommandText = """
                    INSERT INTO qso_create_operations (operation_id, request_digest, local_id, qrz_sync_state, lotw_sync_state)
                    VALUES ($operation, $digest, '', 0, 0)
                    """;
                command.Parameters.AddWithValue("$operation", operationId);
                command.Parameters.AddWithValue("$digest", requestDigest);
                command.ExecuteNonQuery();
                operation = new LogQsoOperation((byte[])requestDigest.Clone(), string.Empty, 0, 0, null, null);
            }
            transaction.Commit();
            return ValueTask.FromResult(operation);
        }
    }

    /// <inheritdoc />
    public ValueTask SetLogQsoOperationSyncAsync(string operationId, int qrzState, int lotwState, string? qrzLogid)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(operationId);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var transaction = _connection.BeginTransaction(deferred: false);
            var prior = GetOperationCore(operationId, transaction);
            using var command = _connection.CreateCommand();
            command.Transaction = transaction;
            command.CommandText = "UPDATE qso_create_operations SET qrz_sync_state = CASE WHEN qrz_sync_state = 2 THEN $qrz ELSE qrz_sync_state END, lotw_sync_state = CASE WHEN lotw_sync_state = 2 THEN $lotw ELSE lotw_sync_state END, qrz_logid = $logid WHERE operation_id = $operation";
            command.Parameters.AddWithValue("$qrz", qrzState);
            command.Parameters.AddWithValue("$lotw", lotwState);
            command.Parameters.AddWithValue("$logid", DBNull.Value);
            command.Parameters.AddWithValue("$operation", operationId);
            if (command.ExecuteNonQuery() != 1)
            {
                throw new KeyNotFoundException("The create operation was not found.");
            }
            using var delete = _connection.CreateCommand();
            delete.Transaction = transaction;
            delete.CommandText = "DELETE FROM qso_upload_claims WHERE create_operation_id = $operation AND revision = $operation AND ((provider = 1 AND $qrz = 4) OR (provider = 2 AND $lotw = 4)) AND EXISTS (SELECT 1 FROM qso_create_operations op WHERE op.operation_id = $operation AND ((qso_upload_claims.provider = 1 AND op.qrz_sync_state = 4) OR (qso_upload_claims.provider = 2 AND op.lotw_sync_state = 4)))";
            delete.Parameters.AddWithValue("$operation", operationId);
            delete.Parameters.AddWithValue("$qrz", qrzState);
            delete.Parameters.AddWithValue("$lotw", lotwState);
            delete.ExecuteNonQuery();
            if (qrzState == 4 && prior is { QrzSyncState: 2, Qso.DeletedAt: not null } &&
                !UploadClaimMetadata.HasAnyQrzLogid(prior.Qso))
            {
                prior.Qso.PendingRemoteDelete = false;
                if (!UpdateQsoCore(prior.Qso, null, transaction))
                {
                    throw new InvalidOperationException("The QSO changed while clearing its pending deletion.");
                }
            }
            transaction.Commit();
        }
        return default;
    }

    private string GetIdentityCore(SqliteTransaction? transaction)
    {
        using var command = _connection.CreateCommand();
        command.Transaction = transaction;
        command.CommandText = "SELECT logbook_id FROM qso_logbook_identity WHERE singleton = 1";
        return command.ExecuteScalar() as string ?? throw new InvalidOperationException("Logbook identity is missing.");
    }

    private LogQsoOperation? GetOperationCore(string operationId, SqliteTransaction? transaction)
    {
        using var command = _connection.CreateCommand();
        command.Transaction = transaction;
        command.CommandText = """
            SELECT op.request_digest, op.local_id, op.qrz_sync_state, op.lotw_sync_state, op.qrz_logid, q.record
            FROM qso_create_operations op LEFT JOIN qsos q ON q.local_id = op.local_id
            WHERE op.operation_id = $operation
            """;
        command.Parameters.AddWithValue("$operation", operationId);
        using var reader = command.ExecuteReader();
        if (!reader.Read())
        {
            return null;
        }
        return new LogQsoOperation((byte[])reader.GetValue(0), reader.GetString(1), reader.GetInt32(2), reader.GetInt32(3),
            reader.IsDBNull(4) ? null : reader.GetString(4), reader.IsDBNull(5) ? null : DecodeQso((byte[])reader.GetValue(5)));
    }
}
