using System.Globalization;
using Microsoft.Data.Sqlite;
using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage.Sqlite;

public sealed partial class SqliteStorage
{
    /// <inheritdoc />
    public ValueTask<QsoRecord?> SoftDeleteQsoWithRemoteIntentAsync(string localId, DateTimeOffset deletedAt, bool deleteFromQrz)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var transaction = _connection.BeginTransaction(deferred: false);
            var current = GetQsoInTransaction(localId, transaction);
            if (current is null)
            {
                return ValueTask.FromResult<QsoRecord?>(null);
            }
            if (GetQrzDeleteAttemptCore(localId, transaction) is not null)
            {
                throw new InvalidOperationException("QRZ deletion status is unknown. Retry QRZ sync before changing this QSO.");
            }
            current.DeletedAt ??= Google.Protobuf.WellKnownTypes.Timestamp.FromDateTimeOffset(deletedAt);
            current.PendingRemoteDelete |= deleteFromQrz && (UploadClaimMetadata.HasAnyQrzLogid(current) ||
                GetUploadClaimCore(localId, CreateSyncProvider.Qrz, transaction) is not null);
            if (!UpdateQsoCore(current, null, transaction))
            {
                throw new InvalidOperationException("The QSO changed. Retry the deletion.");
            }
            transaction.Commit();
            return ValueTask.FromResult<QsoRecord?>(current);
        }
    }

    /// <inheritdoc />
    public ValueTask<QsoRecord?> BeginQrzRemoteDeleteAsync(string localId, string expectedLogid)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);
        ArgumentException.ThrowIfNullOrWhiteSpace(expectedLogid);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var transaction = _connection.BeginTransaction(deferred: false);
            var current = GetQsoInTransaction(localId, transaction);
            var previous = GetQrzDeleteAttemptCore(localId, transaction);
            if (previous is not null && (current is null || current.DeletedAt is null || !current.PendingRemoteDelete ||
                !string.Equals(current.QrzLogid, previous, StringComparison.Ordinal)))
            {
                throw new InvalidOperationException("The QRZ deletion result needs review before this QSO can change.");
            }
            if (current is null || current.DeletedAt is null || !current.PendingRemoteDelete ||
                !string.Equals(current.QrzLogid, expectedLogid, StringComparison.Ordinal))
            {
                return ValueTask.FromResult<QsoRecord?>(null);
            }
            if (!UploadClaimMetadata.IsValidQrzLogid(expectedLogid))
            {
                throw new InvalidOperationException("The QRZ log ID is invalid. Review the QSO before deleting it remotely.");
            }
            using (var check = _connection.CreateCommand())
            {
                check.Transaction = transaction;
                check.CommandText = "SELECT EXISTS(SELECT 1 FROM qso_upload_claims WHERE local_id = $local_id)";
                check.Parameters.AddWithValue("$local_id", localId);
                if (Convert.ToInt64(check.ExecuteScalar(), CultureInfo.InvariantCulture) != 0)
                {
                    throw new InvalidOperationException("Resolve pending uploads before deleting the QSO from QRZ.");
                }
            }
            EnsureQrzLogidAvailableCore(localId, CreateSyncProvider.Qrz, expectedLogid, transaction);
            if (previous is null)
            {
                using var insert = _connection.CreateCommand();
                insert.Transaction = transaction;
                insert.CommandText = "INSERT INTO qso_qrz_delete_attempts(local_id, qrz_logid) VALUES ($local_id, $logid)";
                insert.Parameters.AddWithValue("$local_id", localId);
                insert.Parameters.AddWithValue("$logid", expectedLogid);
                insert.ExecuteNonQuery();
            }
            transaction.Commit();
            return ValueTask.FromResult<QsoRecord?>(current);
        }
    }

    /// <inheritdoc />
    public ValueTask<QsoRecord?> CompleteQrzRemoteDeleteAsync(string localId, string expectedLogid)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);
        ArgumentException.ThrowIfNullOrWhiteSpace(expectedLogid);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var transaction = _connection.BeginTransaction(deferred: false);
            var current = GetQsoInTransaction(localId, transaction);
            var attempt = GetQrzDeleteAttemptCore(localId, transaction);
            if (current is null || current.DeletedAt is null || !current.PendingRemoteDelete ||
                !string.Equals(current.QrzLogid, expectedLogid, StringComparison.Ordinal) ||
                !string.Equals(attempt, expectedLogid, StringComparison.Ordinal))
            {
                throw new InvalidOperationException("The QSO changed during QRZ deletion. Review it before retrying.");
            }
            current.ClearQrzLogid();
            current.PendingRemoteDelete = false;
            current.ExtraFields.Remove("APP_QRZLOG_LOGID");
            current.ExtraFields.Remove("APP_QRZ_LOGID");
            if (!UpdateQsoCore(current, null, transaction, allowQrzDeleteAttempt: true))
            {
                throw new InvalidOperationException("The QSO changed during QRZ deletion. Review it before retrying.");
            }
            using var delete = _connection.CreateCommand();
            delete.Transaction = transaction;
            delete.CommandText = "DELETE FROM qso_qrz_delete_attempts WHERE local_id = $local_id AND qrz_logid = $logid";
            delete.Parameters.AddWithValue("$local_id", localId);
            delete.Parameters.AddWithValue("$logid", expectedLogid);
            if (delete.ExecuteNonQuery() != 1)
            {
                throw new InvalidOperationException("The QRZ deletion state changed. Review it before retrying.");
            }
            transaction.Commit();
            return ValueTask.FromResult<QsoRecord?>(current);
        }
    }

    /// <inheritdoc />
    public ValueTask<bool> PurgeDeletedQsoIfUnchangedAsync(QsoRecord expected)
    {
        ArgumentNullException.ThrowIfNull(expected);
        lock (_lock)
        {
            ThrowIfDisposed();
            using var transaction = _connection.BeginTransaction(deferred: false);
            var current = GetQsoInTransaction(expected.LocalId, transaction);
            if (current?.DeletedAt is null || !QsoRecordEquality.AreEqual(current, expected) ||
                GetQrzDeleteAttemptCore(expected.LocalId, transaction) is not null)
            {
                return ValueTask.FromResult(false);
            }
            using var check = _connection.CreateCommand();
            check.Transaction = transaction;
            check.CommandText = "SELECT EXISTS(SELECT 1 FROM qso_upload_claims WHERE local_id = $local_id)";
            check.Parameters.AddWithValue("$local_id", expected.LocalId);
            if (Convert.ToInt64(check.ExecuteScalar(), CultureInfo.InvariantCulture) != 0)
            {
                return ValueTask.FromResult(false);
            }
            using var delete = _connection.CreateCommand();
            delete.Transaction = transaction;
            delete.CommandText = "DELETE FROM qsos WHERE local_id = $local_id AND deleted_at_ms IS NOT NULL";
            delete.Parameters.AddWithValue("$local_id", expected.LocalId);
            if (delete.ExecuteNonQuery() != 1)
            {
                return ValueTask.FromResult(false);
            }
            using var scrub = _connection.CreateCommand();
            scrub.Transaction = transaction;
            scrub.CommandText = "UPDATE qso_upload_reconciliations SET qrz_logid = NULL WHERE local_id = $local_id";
            scrub.Parameters.AddWithValue("$local_id", expected.LocalId);
            scrub.ExecuteNonQuery();
            transaction.Commit();
            return ValueTask.FromResult(true);
        }
    }

    private string? GetQrzDeleteAttemptCore(string localId, SqliteTransaction? transaction)
    {
        using var command = _connection.CreateCommand();
        command.Transaction = transaction;
        command.CommandText = "SELECT qrz_logid FROM qso_qrz_delete_attempts WHERE local_id = $local_id";
        command.Parameters.AddWithValue("$local_id", localId);
        return command.ExecuteScalar() as string;
    }
}
