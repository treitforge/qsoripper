using System.Globalization;
using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage.Sqlite;

public sealed partial class SqliteStorage
{
    /// <inheritdoc />
    public ValueTask<bool> RepairDuplicateQrzGroupAsync(IReadOnlyList<QsoRecord> expected, QsoRecord mergedKeeper)
    {
        ArgumentNullException.ThrowIfNull(expected);
        ArgumentNullException.ThrowIfNull(mergedKeeper);
        var ids = expected.Select(static qso => qso.LocalId).ToHashSet(StringComparer.Ordinal);
        if (expected.Count == 0 || ids.Count != expected.Count || !ids.Contains(mergedKeeper.LocalId))
        {
            throw new ArgumentException("The QRZ repair group is invalid.", nameof(expected));
        }
        lock (_lock)
        {
            ThrowIfDisposed();
            using var transaction = _connection.BeginTransaction(deferred: false);
            foreach (var qso in expected)
            {
                var current = GetQsoInTransaction(qso.LocalId, transaction);
                if (current is null || !QsoRecordEquality.AreEqual(current, qso) ||
                    GetQrzDeleteAttemptCore(qso.LocalId, transaction) is not null)
                {
                    return ValueTask.FromResult(false);
                }
                using var check = _connection.CreateCommand();
                check.Transaction = transaction;
                check.CommandText = "SELECT EXISTS(SELECT 1 FROM qso_upload_claims WHERE local_id = $local_id)";
                check.Parameters.AddWithValue("$local_id", qso.LocalId);
                if (Convert.ToInt64(check.ExecuteScalar(), CultureInfo.InvariantCulture) != 0)
                {
                    return ValueTask.FromResult(false);
                }
            }
            if (!UpdateQsoCore(mergedKeeper, null, transaction))
            {
                return ValueTask.FromResult(false);
            }
            foreach (var qso in expected)
            {
                if (qso.LocalId == mergedKeeper.LocalId)
                {
                    continue;
                }
                using var scrub = _connection.CreateCommand();
                scrub.Transaction = transaction;
                scrub.CommandText = "UPDATE qso_upload_reconciliations SET qrz_logid = NULL WHERE local_id = $local_id";
                scrub.Parameters.AddWithValue("$local_id", qso.LocalId);
                scrub.ExecuteNonQuery();
                using var delete = _connection.CreateCommand();
                delete.Transaction = transaction;
                delete.CommandText = "DELETE FROM qsos WHERE local_id = $local_id";
                delete.Parameters.AddWithValue("$local_id", qso.LocalId);
                if (delete.ExecuteNonQuery() != 1)
                {
                    throw new InvalidOperationException("The QRZ repair group changed.");
                }
            }
            transaction.Commit();
            return ValueTask.FromResult(true);
        }
    }
}
