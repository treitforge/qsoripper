using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage.Memory;

public sealed partial class MemoryStorage
{
    private readonly Dictionary<string, string> _qrzDeleteAttempts = new(StringComparer.Ordinal);

    /// <inheritdoc />
    public ValueTask<QsoRecord?> SoftDeleteQsoWithRemoteIntentAsync(string localId, DateTimeOffset deletedAt, bool deleteFromQrz)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);
        lock (_lock)
        {
            if (!_qsos.TryGetValue(localId, out var current))
            {
                return ValueTask.FromResult<QsoRecord?>(null);
            }
            if (_qrzDeleteAttempts.ContainsKey(localId))
            {
                throw new InvalidOperationException("QRZ deletion status is unknown. Retry QRZ sync before changing this QSO.");
            }
            current.DeletedAt ??= Google.Protobuf.WellKnownTypes.Timestamp.FromDateTimeOffset(deletedAt);
            current.PendingRemoteDelete |= deleteFromQrz && (UploadClaimMetadata.HasAnyQrzLogid(current) ||
                _uploadClaims.ContainsKey((localId, CreateSyncProvider.Qrz)));
            return ValueTask.FromResult<QsoRecord?>(current.Clone());
        }
    }

    /// <inheritdoc />
    public ValueTask<QsoRecord?> BeginQrzRemoteDeleteAsync(string localId, string expectedLogid)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);
        ArgumentException.ThrowIfNullOrWhiteSpace(expectedLogid);
        lock (_lock)
        {
            _qsos.TryGetValue(localId, out var current);
            _qrzDeleteAttempts.TryGetValue(localId, out var previous);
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
            if (_uploadClaims.Keys.Any(key => key.Item1 == localId))
            {
                throw new InvalidOperationException("Resolve pending uploads before deleting the QSO from QRZ.");
            }
            EnsureQrzLogidAvailableCore(localId, CreateSyncProvider.Qrz, expectedLogid);
            _qrzDeleteAttempts.TryAdd(localId, expectedLogid);
            return ValueTask.FromResult<QsoRecord?>(current.Clone());
        }
    }

    /// <inheritdoc />
    public ValueTask<QsoRecord?> CompleteQrzRemoteDeleteAsync(string localId, string expectedLogid)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);
        ArgumentException.ThrowIfNullOrWhiteSpace(expectedLogid);
        lock (_lock)
        {
            if (!_qsos.TryGetValue(localId, out var current) || current.DeletedAt is null || !current.PendingRemoteDelete ||
                !string.Equals(current.QrzLogid, expectedLogid, StringComparison.Ordinal) ||
                !_qrzDeleteAttempts.TryGetValue(localId, out var attempt) ||
                !string.Equals(attempt, expectedLogid, StringComparison.Ordinal))
            {
                throw new InvalidOperationException("The QSO changed during QRZ deletion. Review it before retrying.");
            }
            current.ClearQrzLogid();
            current.PendingRemoteDelete = false;
            current.ExtraFields.Remove("APP_QRZLOG_LOGID");
            current.ExtraFields.Remove("APP_QRZ_LOGID");
            UpdateQrzLogidIndexCore(localId, current);
            _qrzDeleteAttempts.Remove(localId);
            return ValueTask.FromResult<QsoRecord?>(current.Clone());
        }
    }

    /// <inheritdoc />
    public ValueTask<bool> PurgeDeletedQsoIfUnchangedAsync(QsoRecord expected)
    {
        ArgumentNullException.ThrowIfNull(expected);
        lock (_lock)
        {
            if (!_qsos.TryGetValue(expected.LocalId, out var current) || current.DeletedAt is null ||
                !QsoRecordEquality.AreEqual(current, expected) || _qrzDeleteAttempts.ContainsKey(expected.LocalId) ||
                _uploadClaims.Keys.Any(key => key.Item1 == expected.LocalId))
            {
                return ValueTask.FromResult(false);
            }
            ScrubUploadAuditCore(expected.LocalId);
            UpdateQrzLogidIndexCore(expected.LocalId, null);
            return ValueTask.FromResult(_qsos.Remove(expected.LocalId));
        }
    }
}
