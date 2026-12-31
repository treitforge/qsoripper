using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Microsoft.Data.Sqlite;
using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage.Sqlite;

#pragma warning disable CA2000 // The returned guard transfers ownership to the caller.
public sealed partial class SqliteStorage
{
    private readonly SemaphoreSlim[] _memoryUploadGuards = Enumerable.Range(0, 64).Select(static _ => new SemaphoreSlim(1, 1)).ToArray();

    /// <inheritdoc />
    public ValueTask<IDisposable?> TryAcquireUploadGuardAsync(string localId, CreateSyncProvider provider)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);
        string databasePath;
        string identity;
        lock (_lock)
        {
            ThrowIfDisposed();
            using var command = _connection.CreateCommand();
            command.CommandText = "PRAGMA database_list";
            using var reader = command.ExecuteReader();
            if (!reader.Read())
            {
                throw new InvalidOperationException("The database path is unavailable.");
            }
            databasePath = reader.GetString(2);
            reader.Close();
            identity = GetIdentityCore(null);
        }
        if (string.IsNullOrEmpty(databasePath))
        {
            var semaphore = _memoryUploadGuards[UploadGuardStripe.Get(identity, provider, localId)];
            return ValueTask.FromResult<IDisposable?>(semaphore.Wait(0) ? new MemoryGuard(semaphore) : null);
        }

        var directory = CanonicalDatabasePath.Get(databasePath) + ".qsoripper-upload-locks";
        Directory.CreateDirectory(directory);
        var index = UploadGuardStripe.Get(identity, provider, localId);
        var connection = new SqliteConnection(new SqliteConnectionStringBuilder
        {
            DataSource = Path.Combine(directory, $"{index:x2}.db"),
            Mode = SqliteOpenMode.ReadWriteCreate,
            Pooling = false,
            DefaultTimeout = 1,
        }.ConnectionString);
        try
        {
            connection.Open();
            var result = SQLitePCL.raw.sqlite3_exec(connection.Handle!, "BEGIN IMMEDIATE");
            if ((result & 0xff) is 5 or 6)
            {
                connection.Dispose();
                return ValueTask.FromResult<IDisposable?>(null);
            }
            if (result != 0)
            {
                throw new SqliteException("Could not acquire the upload guard.", result);
            }
            return ValueTask.FromResult<IDisposable?>(connection);
        }
        catch (SqliteException exception) when (exception.SqliteErrorCode is 5 or 6)
        {
            connection.Dispose();
            return ValueTask.FromResult<IDisposable?>(null);
        }
        catch
        {
            connection.Dispose();
            throw;
        }
    }

    /// <inheritdoc />
    public ValueTask<IReadOnlyList<UploadClaim>> ListUploadClaimsAsync()
    {
        lock (_lock)
        {
            ThrowIfDisposed();
            using var command = _connection.CreateCommand();
            command.CommandText = "SELECT local_id, provider, revision, attempted_qso, attempted_at_seconds, attempted_at_nanos, create_operation_id FROM qso_upload_claims ORDER BY attempted_at_seconds, local_id, provider";
            using var reader = command.ExecuteReader();
            var claims = new List<UploadClaim>();
            while (reader.Read())
            {
                claims.Add(ReadClaim(reader));
            }
            return ValueTask.FromResult<IReadOnlyList<UploadClaim>>(claims);
        }
    }

    /// <inheritdoc />
    public ValueTask<UploadClaim?> BeginUploadClaimAsync(QsoRecord snapshot, CreateSyncProvider provider, string? createOperationId)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var transaction = _connection.BeginTransaction(deferred: false);
            var current = GetQsoInTransaction(snapshot.LocalId, transaction);
            if (current is null || !UploadClaimMetadata.IsEligible(current, provider))
            {
                return ValueTask.FromResult<UploadClaim?>(null);
            }
            EnsureQrzLogidAvailableCore(current.LocalId, provider, current.QrzLogid, transaction);
            var existing = GetUploadClaimCore(snapshot.LocalId, provider, transaction);
            if (existing is not null)
            {
                var operation = createOperationId is null ? null : GetOperationCore(createOperationId, transaction);
                if (createOperationId is null || existing.CreateOperationId != createOperationId || existing.Revision != createOperationId ||
                    operation is null || (provider == CreateSyncProvider.Qrz ? operation.QrzSyncState : operation.LotwSyncState) != 2)
                {
                    return ValueTask.FromResult<UploadClaim?>(null);
                }
                using var update = _connection.CreateCommand();
                update.Transaction = transaction;
                update.CommandText = "UPDATE qso_upload_claims SET attempted_qso = $qso WHERE local_id = $id AND provider = $provider AND revision = $revision";
                update.Parameters.AddWithValue("$qso", current.ToByteArray());
                update.Parameters.AddWithValue("$id", snapshot.LocalId);
                update.Parameters.AddWithValue("$provider", ProviderNumber(provider));
                update.Parameters.AddWithValue("$revision", existing.Revision);
                update.ExecuteNonQuery();
                transaction.Commit();
                return ValueTask.FromResult<UploadClaim?>(existing with { AttemptedQso = current });
            }
            if (createOperationId is not null)
            {
                return ValueTask.FromResult<UploadClaim?>(null);
            }
            var claim = InsertUploadClaimCore(current, provider, Guid.NewGuid().ToString(), null, transaction);
            transaction.Commit();
            return ValueTask.FromResult<UploadClaim?>(claim);
        }
    }

    /// <inheritdoc />
    public ValueTask CompleteUploadClaimAsync(UploadClaim claim, string? qrzLogid)
    {
        ArgumentNullException.ThrowIfNull(claim);
        return FinishUploadClaimAsync(null, claim, null, qrzLogid);
    }

    /// <inheritdoc />
    public ValueTask FailUnsentLotwUploadAsync(UploadClaim claim)
    {
        ArgumentNullException.ThrowIfNull(claim);
        return FinishUploadClaimAsync(null, claim, null, null, lotwNotSent: true);
    }

    /// <inheritdoc />
    public ValueTask ResolveUploadClaimAsync(string expectedIdentity, UploadClaim claim, UploadClaimResolution resolution, string? qrzLogid)
    {
        ArgumentNullException.ThrowIfNull(claim);
        return FinishUploadClaimAsync(expectedIdentity, claim, resolution, qrzLogid);
    }

    private ValueTask FinishUploadClaimAsync(string? identity, UploadClaim expected, UploadClaimResolution? resolution,
        string? qrzLogid, bool lotwNotSent = false)
    {
        lock (_lock)
        {
            ThrowIfDisposed();
            using var transaction = _connection.BeginTransaction(deferred: false);
            if (identity is not null && GetIdentityCore(transaction) != identity)
            {
                throw new LogbookIdentityMismatchException();
            }
            var claim = GetUploadClaimCore(expected.LocalId, expected.Provider, transaction);
            if (claim is null || claim.Revision != expected.Revision)
            {
                throw new InvalidOperationException("The upload state changed. Refresh and try again.");
            }
            if (GetQrzDeleteAttemptCore(claim.LocalId, transaction) is not null)
            {
                throw new InvalidOperationException("QRZ deletion status is unknown. Retry QRZ sync before changing this QSO.");
            }
            var current = GetQsoInTransaction(claim.LocalId, transaction)
                ?? throw new InvalidOperationException("The local QSO is unavailable.");
            var recordChanged = false;
            if (lotwNotSent)
            {
                if (claim.Provider != CreateSyncProvider.Lotw ||
                    (claim.CreateOperationId is { } id && GetOperationCore(id, transaction)?.LotwSyncState != 2))
                {
                    throw new InvalidOperationException("Expected a pending LoTW upload.");
                }
                if (UploadClaimMetadata.IsEligible(current, claim.Provider))
                {
                    current.LotwSyncStatus = LotwSyncStatus.Failed;
                    recordChanged = true;
                }
            }
            else if (resolution is null or UploadClaimResolution.AlreadyUploaded)
            {
                EnsureQrzLogidAvailableCore(claim.LocalId, claim.Provider, qrzLogid, transaction);
                UploadClaimMetadata.Apply(current, claim, qrzLogid);
                recordChanged = true;
            }
            else if (resolution != UploadClaimResolution.VerifiedNotUploadedAllowRetry)
            {
                throw new ArgumentOutOfRangeException(nameof(resolution));
            }
            else if (claim.Provider == CreateSyncProvider.Qrz && current.DeletedAt is not null &&
                !UploadClaimMetadata.HasAnyQrzLogid(current))
            {
                current.PendingRemoteDelete = false;
                recordChanged = true;
            }
            if (recordChanged)
            {
                using var update = _connection.CreateCommand();
                update.Transaction = transaction;
                update.CommandText = "UPDATE qsos SET qrz_logid = $qrz, sync_status = $sync, pending_remote_delete = $pending, record = $record WHERE local_id = $id";
                update.Parameters.AddWithValue("$qrz", string.IsNullOrEmpty(current.QrzLogid) ? DBNull.Value : current.QrzLogid);
                update.Parameters.AddWithValue("$sync", (int)current.SyncStatus);
                update.Parameters.AddWithValue("$pending", current.PendingRemoteDelete ? 1 : 0);
                update.Parameters.AddWithValue("$record", current.ToByteArray());
                update.Parameters.AddWithValue("$id", current.LocalId);
                update.ExecuteNonQuery();
            }

            if (claim.CreateOperationId is not null)
            {
                using var updateOperation = _connection.CreateCommand();
                updateOperation.Transaction = transaction;
#pragma warning disable CA2100 // Both statements are constants selected by the provider enum.
                updateOperation.CommandText = claim.Provider == CreateSyncProvider.Qrz
                    ? "UPDATE qso_create_operations SET qrz_sync_state = $state WHERE operation_id = $operation"
                    : "UPDATE qso_create_operations SET lotw_sync_state = $state WHERE operation_id = $operation";
#pragma warning restore CA2100
                updateOperation.Parameters.AddWithValue("$state", lotwNotSent || resolution == UploadClaimResolution.VerifiedNotUploadedAllowRetry ? 4 : 3);
                updateOperation.Parameters.AddWithValue("$operation", claim.CreateOperationId);
                updateOperation.ExecuteNonQuery();
            }
            if (resolution is not null)
            {
                var now = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow);
                using var audit = _connection.CreateCommand();
                audit.Transaction = transaction;
                audit.CommandText = "INSERT INTO qso_upload_reconciliations (revision,local_id,provider,action,qrz_logid,resolved_at_seconds,resolved_at_nanos) VALUES ($revision,$id,$provider,$action,$logid,$seconds,$nanos)";
                audit.Parameters.AddWithValue("$revision", claim.Revision);
                audit.Parameters.AddWithValue("$id", claim.LocalId);
                audit.Parameters.AddWithValue("$provider", ProviderNumber(claim.Provider));
                audit.Parameters.AddWithValue("$action", (int)resolution.Value);
                audit.Parameters.AddWithValue("$logid", (object?)qrzLogid ?? DBNull.Value);
                audit.Parameters.AddWithValue("$seconds", now.Seconds);
                audit.Parameters.AddWithValue("$nanos", now.Nanos);
                audit.ExecuteNonQuery();
            }
            using var delete = _connection.CreateCommand();
            delete.Transaction = transaction;
            delete.CommandText = "DELETE FROM qso_upload_claims WHERE local_id = $id AND provider = $provider AND revision = $revision";
            delete.Parameters.AddWithValue("$id", claim.LocalId);
            delete.Parameters.AddWithValue("$provider", ProviderNumber(claim.Provider));
            delete.Parameters.AddWithValue("$revision", claim.Revision);
            if (delete.ExecuteNonQuery() != 1)
            {
                throw new InvalidOperationException("The upload state changed.");
            }
            transaction.Commit();
        }
        return default;
    }

    private UploadClaim InsertUploadClaimCore(QsoRecord qso, CreateSyncProvider provider, string revision, string? operationId, SqliteTransaction transaction)
    {
        var now = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow);
        using var insert = _connection.CreateCommand();
        insert.Transaction = transaction;
        insert.CommandText = "INSERT INTO qso_upload_claims (local_id,provider,revision,attempted_qso,attempted_at_seconds,attempted_at_nanos,create_operation_id) VALUES ($id,$provider,$revision,$qso,$seconds,$nanos,$operation)";
        insert.Parameters.AddWithValue("$id", qso.LocalId);
        insert.Parameters.AddWithValue("$provider", ProviderNumber(provider));
        insert.Parameters.AddWithValue("$revision", revision);
        insert.Parameters.AddWithValue("$qso", qso.ToByteArray());
        insert.Parameters.AddWithValue("$seconds", now.Seconds);
        insert.Parameters.AddWithValue("$nanos", now.Nanos);
        insert.Parameters.AddWithValue("$operation", (object?)operationId ?? DBNull.Value);
        insert.ExecuteNonQuery();
        return new UploadClaim(qso.LocalId, provider, revision, qso.Clone(), now, operationId);
    }

    private void EnsureQrzLogidAvailableCore(string localId, CreateSyncProvider provider, string? qrzLogid, SqliteTransaction transaction)
    {
        if (provider != CreateSyncProvider.Qrz || string.IsNullOrWhiteSpace(qrzLogid))
        {
            return;
        }

        using var command = _connection.CreateCommand();
        command.Transaction = transaction;
        command.CommandText = """
            SELECT record FROM qsos WHERE local_id != $local_id AND
                (CASE WHEN qrz_logid <> '' AND qrz_logid NOT GLOB '*[^0-9]*' THEN COALESCE(NULLIF(ltrim(qrz_logid,'0'),''),'0') ELSE qrz_logid END) = $logid
            UNION ALL
            SELECT record FROM qsos INDEXED BY idx_qsos_legacy_qrz_candidates WHERE local_id != $local_id AND
                (instr(record,X'4150505F51525A4C4F475F4C4F474944')>0 OR instr(record,X'4150505F51525A5F4C4F474944')>0)
            """;
        command.Parameters.AddWithValue("$local_id", localId);
        command.Parameters.AddWithValue("$logid", UploadClaimMetadata.NormalizeQrzLogid(qrzLogid));
        using var reader = command.ExecuteReader();
        while (reader.Read())
        {
            var other = DecodeQso((byte[])reader[0]);
            if (UploadClaimMetadata.HasQrzLogid(other, qrzLogid))
            {
                throw new InvalidOperationException("This QRZ log ID is linked to another QSO. Check the remote log.");
            }
        }
    }

    private UploadClaim? GetUploadClaimCore(string localId, CreateSyncProvider provider, SqliteTransaction transaction)
    {
        using var command = _connection.CreateCommand();
        command.Transaction = transaction;
        command.CommandText = "SELECT local_id, provider, revision, attempted_qso, attempted_at_seconds, attempted_at_nanos, create_operation_id FROM qso_upload_claims WHERE local_id = $id AND provider = $provider";
        command.Parameters.AddWithValue("$id", localId);
        command.Parameters.AddWithValue("$provider", ProviderNumber(provider));
        using var reader = command.ExecuteReader();
        return reader.Read() ? ReadClaim(reader) : null;
    }

    private QsoRecord? GetQsoInTransaction(string localId, SqliteTransaction transaction)
    {
        using var command = _connection.CreateCommand();
        command.Transaction = transaction;
        command.CommandText = "SELECT record FROM qsos WHERE local_id = $id";
        command.Parameters.AddWithValue("$id", localId);
        return command.ExecuteScalar() is byte[] bytes ? DecodeQso(bytes) : null;
    }

    private static UploadClaim ReadClaim(SqliteDataReader reader) => new(reader.GetString(0),
        reader.GetInt32(1) == 1 ? CreateSyncProvider.Qrz : CreateSyncProvider.Lotw,
        reader.GetString(2), DecodeQso((byte[])reader[3]),
        new Timestamp { Seconds = reader.GetInt64(4), Nanos = reader.GetInt32(5) },
        reader.IsDBNull(6) ? null : reader.GetString(6));

    private static int ProviderNumber(CreateSyncProvider provider) => provider switch
    {
        CreateSyncProvider.Qrz => 1,
        CreateSyncProvider.Lotw => 2,
        _ => throw new ArgumentOutOfRangeException(nameof(provider)),
    };

#pragma warning disable CA2213 // The store owns the shared semaphore.
    private sealed class MemoryGuard(SemaphoreSlim semaphore) : IDisposable
    {
        private SemaphoreSlim? _semaphore = semaphore;
        public void Dispose() => Interlocked.Exchange(ref _semaphore, null)?.Release();
    }
#pragma warning restore CA2213
}
