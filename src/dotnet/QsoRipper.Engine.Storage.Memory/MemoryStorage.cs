using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage.Memory;

/// <summary>
/// In-memory implementation of <see cref="IEngineStorage"/>.
/// Thread-safe via <see cref="Lock"/>. QSO records are cloned on read/write
/// to prevent callers from mutating stored data.
/// </summary>
public sealed partial class MemoryStorage : IEngineStorage, ILogbookStore, ILookupSnapshotStore
{
    private readonly Lock _lock = new();
    private readonly SortedDictionary<string, QsoRecord> _qsos = new(StringComparer.Ordinal);
    private readonly string _logbookIdentity = Guid.NewGuid().ToString();
    private readonly Dictionary<string, LogQsoOperation> _createOperations = new(StringComparer.Ordinal);
    private readonly Dictionary<string, List<string>> _createOperationsByLocalId = new(StringComparer.Ordinal);
    private readonly Dictionary<string, LookupSnapshot> _lookupSnapshots = new(StringComparer.OrdinalIgnoreCase);
    private SyncMetadata _syncMetadata = new();

    /// <inheritdoc />
    public string BackendName => "memory";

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
            if (_qsos.ContainsKey(qso.LocalId))
            {
                throw StorageException.Duplicate("QsoRecord", qso.LocalId);
            }
            PutQsoCore(qso);
        }

        return default;
    }

    /// <inheritdoc />
    public ValueTask<bool> UpdateQsoAsync(QsoRecord qso)
    {
        ArgumentNullException.ThrowIfNull(qso);

        lock (_lock)
        {
            if (!_qsos.ContainsKey(qso.LocalId) || _qrzDeleteAttempts.ContainsKey(qso.LocalId))
            {
                return new ValueTask<bool>(false);
            }

            PutQsoCore(qso);
            return new ValueTask<bool>(true);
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
            if (!_qsos.TryGetValue(expected.LocalId, out var current) || !QsoRecordEquality.AreEqual(current, expected) ||
                _qrzDeleteAttempts.ContainsKey(expected.LocalId))
            {
                return new ValueTask<bool>(false);
            }

            PutQsoCore(replacement);
            return new ValueTask<bool>(true);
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
            if (!_qsos.TryGetValue(expected.LocalId, out var current) || !QsoRecordEquality.AreEqual(current, expected) ||
                _uploadClaims.ContainsKey((expected.LocalId, CreateSyncProvider.Qrz)) || _qrzDeleteAttempts.ContainsKey(expected.LocalId))
            {
                return ValueTask.FromResult(false);
            }
            EnsureQrzLogidAvailableCore(expected.LocalId, CreateSyncProvider.Qrz, replacement.QrzLogid);
            PutQsoCore(replacement);
            return ValueTask.FromResult(true);
        }
    }

    /// <inheritdoc />
    public ValueTask<QsoRecord?> UpdateQrzSyncMetadataAsync(
        string localId,
        Timestamp? expectedUpdatedAt,
        string qrzLogid)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);
        ArgumentException.ThrowIfNullOrWhiteSpace(qrzLogid);

        lock (_lock)
        {
            if (!_qsos.TryGetValue(localId.Trim(), out var stored) || _qrzDeleteAttempts.ContainsKey(localId.Trim()))
            {
                return new ValueTask<QsoRecord?>((QsoRecord?)null);
            }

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

            UpdateQrzLogidIndexCore(stored.LocalId, stored);
            return new ValueTask<QsoRecord?>(stored.Clone());
        }
    }

    /// <inheritdoc />
    public ValueTask<bool> DeleteQsoAsync(string localId)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);

        lock (_lock)
        {
            if (_uploadClaims.Keys.Any(key => key.Item1 == localId.Trim()) || _qrzDeleteAttempts.ContainsKey(localId.Trim()))
            {
                throw new InvalidOperationException("Resolve the QSO's pending uploads before deleting it.");
            }
            ScrubUploadAuditCore(localId.Trim());
            return new ValueTask<bool>(RemoveQsoCore(localId.Trim()));
        }
    }

    /// <inheritdoc />
    public ValueTask<bool> SoftDeleteQsoAsync(string localId, DateTimeOffset deletedAt, bool pendingRemoteDelete)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);

        lock (_lock)
        {
            if (!_qsos.TryGetValue(localId.Trim(), out var stored))
            {
                return new ValueTask<bool>(false);
            }
            if (_qrzDeleteAttempts.ContainsKey(localId.Trim()))
            {
                throw new InvalidOperationException("QRZ deletion status is unknown. Retry QRZ sync before changing this QSO.");
            }

            stored.DeletedAt ??= Timestamp.FromDateTimeOffset(deletedAt);
            stored.PendingRemoteDelete |= pendingRemoteDelete;
            return new ValueTask<bool>(true);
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
            if (_qrzDeleteAttempts.ContainsKey(localId.Trim()))
            {
                throw new InvalidOperationException("QRZ deletion status is unknown. Retry QRZ sync before restoring this QSO.");
            }
            if (!_qsos.TryGetValue(localId.Trim(), out var stored))
            {
                return false;
            }

            var demote = stored.DeletedAt is not null && string.IsNullOrWhiteSpace(stored.QrzLogid) &&
                stored.SyncStatus == SyncStatus.Synced;
            stored.DeletedAt = null;
            stored.PendingRemoteDelete = false;
            if (demote)
            {
                stored.SyncStatus = SyncStatus.LocalOnly;
                stored.UpdatedAt = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow);
            }
            return true;
        }
    }

    /// <inheritdoc />
    public ValueTask<QsoRecord?> GetQsoAsync(string localId)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);

        lock (_lock)
        {
            if (_qsos.TryGetValue(localId.Trim(), out var stored))
            {
                return new ValueTask<QsoRecord?>(stored.Clone());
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
            IEnumerable<QsoRecord> items = _qsos.Values;

            items = query.DeletedFilter switch
            {
                DeletedRecordsFilter.ActiveOnly => items.Where(q => q.DeletedAt is null),
                DeletedRecordsFilter.DeletedOnly => items.Where(q => q.DeletedAt is not null),
                DeletedRecordsFilter.All => items,
                _ => items.Where(q => q.DeletedAt is null),
            };

            if (query.After is { } after)
            {
                items = items.Where(q => ToOffset(q.UtcTimestamp) >= after);
            }

            if (query.Before is { } before)
            {
                items = items.Where(q => ToOffset(q.UtcTimestamp) <= before);
            }

            if (!string.IsNullOrWhiteSpace(query.CallsignFilter))
            {
                var filter = query.CallsignFilter.Trim();
                items = items.Where(q =>
                    q.WorkedCallsign.Contains(filter, StringComparison.OrdinalIgnoreCase)
                    || q.StationCallsign.Contains(filter, StringComparison.OrdinalIgnoreCase));
            }

            if (query.BandFilter is { } band)
            {
                items = items.Where(q => q.Band == band);
            }

            if (query.ModeFilter is { } mode)
            {
                items = items.Where(q => q.Mode == mode);
            }

            if (query.ActivationSessionId is { } sessionId)
            {
                items = items.Where(q => q.HasActivationSessionId && q.ActivationSessionId == sessionId);
            }

            if (!string.IsNullOrWhiteSpace(query.ContestId))
            {
                items = items.Where(q =>
                    string.Equals(q.ContestId, query.ContestId, StringComparison.OrdinalIgnoreCase));
            }

            items = query.Sort == QsoSortOrder.OldestFirst
                ? items.OrderBy(q => ToOffset(q.UtcTimestamp)).ThenBy(q => q.LocalId, StringComparer.Ordinal)
                : items.OrderByDescending(q => ToOffset(q.UtcTimestamp)).ThenByDescending(q => q.LocalId, StringComparer.Ordinal);

            if (query.Offset > 0)
            {
                items = items.Skip(query.Offset);
            }

            if (query.Limit is { } limit)
            {
                items = items.Take(limit);
            }

            IReadOnlyList<QsoRecord> result = items.Select(q => q.Clone()).ToArray();
            return new ValueTask<IReadOnlyList<QsoRecord>>(result);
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

        lock (_lock)
        {
            var matching = _qsos.Values
                .Where(q => q.DeletedAt is null
                    && string.Equals(q.WorkedCallsign, normalized, StringComparison.OrdinalIgnoreCase))
                .ToList();

            var total = matching.Count;
            if (limit <= 0 || total == 0)
            {
                return new ValueTask<QsoHistoryPage>(new QsoHistoryPage(Array.Empty<QsoRecord>(), total));
            }

            var ordered = matching
                .OrderByDescending(q => ToOffset(q.UtcTimestamp))
                .ThenByDescending(q => q.LocalId, StringComparer.Ordinal)
                .Take(limit)
                .Select(q => q.Clone())
                .ToArray();

            return new ValueTask<QsoHistoryPage>(new QsoHistoryPage(ordered, total));
        }
    }

    /// <inheritdoc />
    public ValueTask<int> PurgeDeletedQsosAsync(IReadOnlyList<string>? localIds, DateTimeOffset? olderThan)
    {
        lock (_lock)
        {
            var idFilter = localIds is not null ? new HashSet<string>(localIds, StringComparer.Ordinal) : null;
            var toRemove = new List<string>();

            foreach (var (key, qso) in _qsos)
            {
                if (qso.DeletedAt is null)
                {
                    continue;
                }

                if (idFilter is not null && !idFilter.Contains(key))
                {
                    continue;
                }

                if (olderThan is { } cutoff && ToOffset(qso.DeletedAt) > cutoff)
                {
                    continue;
                }

                if (_uploadClaims.Keys.Any(claim => claim.Item1 == key) || _qrzDeleteAttempts.ContainsKey(key))
                {
                    throw new InvalidOperationException("Resolve the QSO's pending uploads before purging it.");
                }

                toRemove.Add(key);
            }

            foreach (var key in toRemove)
            {
                ScrubUploadAuditCore(key);
                RemoveQsoCore(key);
            }

            return new ValueTask<int>(toRemove.Count);
        }
    }

    /// <inheritdoc />
    public ValueTask<LogbookCounts> GetCountsAsync()
    {
        lock (_lock)
        {
            var active = _qsos.Values.Where(q => q.DeletedAt is null).ToArray();
            var pending = active.Count(q => q.SyncStatus != SyncStatus.Synced);
            return new ValueTask<LogbookCounts>(new LogbookCounts(active.Length, pending));
        }
    }

    /// <inheritdoc />
    public ValueTask<SyncMetadata> GetSyncMetadataAsync()
    {
        lock (_lock)
        {
            return new ValueTask<SyncMetadata>(_syncMetadata);
        }
    }

    /// <inheritdoc />
    public ValueTask UpdateProviderMetadataAsync(CreateSyncProvider provider, SyncMetadata metadata)
    {
        ArgumentNullException.ThrowIfNull(metadata);
        lock (_lock)
        {
            _syncMetadata = provider switch
            {
                CreateSyncProvider.Qrz => _syncMetadata with
                {
                    QrzQsoCount = metadata.QrzQsoCount,
                    LastSync = metadata.LastSync,
                    QrzLogbookOwner = metadata.QrzLogbookOwner,
                },
                CreateSyncProvider.Lotw => _syncMetadata with
                {
                    LotwLastSync = metadata.LotwLastSync,
                    LotwLastQsl = metadata.LotwLastQsl,
                },
                _ => throw new ArgumentOutOfRangeException(nameof(provider)),
            };
        }
        return default;
    }

    /// <inheritdoc />
    public ValueTask UpsertSyncMetadataAsync(SyncMetadata metadata)
    {
        ArgumentNullException.ThrowIfNull(metadata);

        lock (_lock)
        {
            _syncMetadata = metadata;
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
            if (_lookupSnapshots.TryGetValue(key, out var snapshot))
            {
                return new ValueTask<LookupSnapshot?>(snapshot with { Result = snapshot.Result.Clone() });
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
            _lookupSnapshots[key] = snapshot with { Result = snapshot.Result.Clone() };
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
            return new ValueTask<bool>(_lookupSnapshots.Remove(key));
        }
    }

    // ──────────────────────────────────────────────
    //  Helpers
    // ──────────────────────────────────────────────

    private static string NormalizeCallsign(string callsign) => callsign.Trim().ToUpperInvariant();

    private static DateTimeOffset ToOffset(Timestamp? ts)
        => ts is null ? DateTimeOffset.MinValue : ts.ToDateTimeOffset();
    /// <inheritdoc />
    public ValueTask<string> GetLogbookIdentityAsync() => ValueTask.FromResult(_logbookIdentity);

    /// <inheritdoc />
    public ValueTask<LogQsoOperation?> GetLogQsoOperationAsync(string operationId)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(operationId);
        lock (_lock)
        {
            return ValueTask.FromResult(_createOperations.TryGetValue(operationId, out var operation)
                ? GetOperationSnapshot(operation) : null);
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
            if (!string.Equals(_logbookIdentity, expectedIdentity, StringComparison.Ordinal))
            {
                throw new LogbookIdentityMismatchException();
            }
            if (_createOperations.TryGetValue(operationId, out var operation))
            {
                if (!operation.RequestDigest.Span.SequenceEqual(requestDigest))
                {
                    throw new LogQsoOperationMismatchException();
                }
                return ValueTask.FromResult(new LogQsoOnceInsertResult(GetOperationSnapshot(operation), false));
            }
            if (_qsos.ContainsKey(proposed.LocalId))
            {
                throw StorageException.Duplicate("QsoRecord", proposed.LocalId);
            }
            PutQsoCore(proposed);
            operation = new LogQsoOperation((byte[])requestDigest.Clone(), proposed.LocalId,
                initialQrzState, initialLotwState, null, null);
            _createOperations.Add(operationId, operation);
            if (!_createOperationsByLocalId.TryGetValue(proposed.LocalId, out var operationIds))
            {
                operationIds = [];
                _createOperationsByLocalId.Add(proposed.LocalId, operationIds);
            }
            operationIds.Add(operationId);
            if (initialQrzState is 2 or 5)
            {
                InsertUploadClaimCore(proposed, CreateSyncProvider.Qrz, operationId, operationId);
            }
            if (initialLotwState is 2 or 5)
            {
                InsertUploadClaimCore(proposed, CreateSyncProvider.Lotw, operationId, operationId);
            }
            return ValueTask.FromResult(new LogQsoOnceInsertResult(GetOperationSnapshot(operation), true));
        }
    }

    /// <inheritdoc />
    public ValueTask<bool> HasUnresolvedCreateSyncAsync(string localId, CreateSyncProvider provider)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);
        if (provider is not (CreateSyncProvider.Qrz or CreateSyncProvider.Lotw))
        {
            throw new ArgumentOutOfRangeException(nameof(provider));
        }
        lock (_lock)
        {
            return ValueTask.FromResult(_createOperationsByLocalId.TryGetValue(localId, out var operationIds) &&
                operationIds.Any(operationId =>
                {
                    var operation = _createOperations[operationId];
                    return (provider == CreateSyncProvider.Qrz ? operation.QrzSyncState : operation.LotwSyncState) is 2 or 5;
                }));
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
            if (!string.Equals(_logbookIdentity, expectedIdentity, StringComparison.Ordinal))
            {
                throw new LogbookIdentityMismatchException();
            }
            if (_createOperations.TryGetValue(operationId, out var operation))
            {
                if (!operation.RequestDigest.Span.SequenceEqual(requestDigest))
                {
                    throw new LogQsoOperationMismatchException();
                }
                return ValueTask.FromResult(GetOperationSnapshot(operation));
            }
            operation = new LogQsoOperation((byte[])requestDigest.Clone(), string.Empty, 0, 0, null, null);
            _createOperations.Add(operationId, operation);
            return ValueTask.FromResult(GetOperationSnapshot(operation));
        }
    }

    /// <inheritdoc />
    public ValueTask SetLogQsoOperationSyncAsync(string operationId, int qrzState, int lotwState, string? qrzLogid)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(operationId);
        lock (_lock)
        {
            if (!_createOperations.TryGetValue(operationId, out var operation))
            {
                throw new KeyNotFoundException("The create operation was not found.");
            }
            _createOperations[operationId] = operation with
            {
                QrzSyncState = operation.QrzSyncState == 2 ? qrzState : operation.QrzSyncState,
                LotwSyncState = operation.LotwSyncState == 2 ? lotwState : operation.LotwSyncState,
                QrzLogid = null,
            };
            if (qrzState == 4 && operation.QrzSyncState == 2 &&
                _uploadClaims.TryGetValue((operation.LocalId, CreateSyncProvider.Qrz), out var qrzClaim) && qrzClaim.Revision == operationId)
            {
                _uploadClaims.Remove((operation.LocalId, CreateSyncProvider.Qrz));
                if (_qsos.TryGetValue(operation.LocalId, out var qso) && qso.DeletedAt is not null &&
                    !UploadClaimMetadata.HasAnyQrzLogid(qso))
                {
                    qso.PendingRemoteDelete = false;
                }
            }
            if (lotwState == 4 && operation.LotwSyncState == 2 &&
                _uploadClaims.TryGetValue((operation.LocalId, CreateSyncProvider.Lotw), out var lotwClaim) && lotwClaim.Revision == operationId)
            {
                _uploadClaims.Remove((operation.LocalId, CreateSyncProvider.Lotw));
            }
        }
        return default;
    }

    private LogQsoOperation GetOperationSnapshot(LogQsoOperation operation)
    {
        _qsos.TryGetValue(operation.LocalId, out var qso);
        return operation with { RequestDigest = operation.RequestDigest.ToArray(), Qso = qso?.Clone() };
    }
}
