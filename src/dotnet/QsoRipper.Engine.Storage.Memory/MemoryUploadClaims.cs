using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage.Memory;

#pragma warning disable CA2000 // The returned guard transfers ownership to the caller.
public sealed partial class MemoryStorage
{
    private readonly Dictionary<(string, CreateSyncProvider), UploadClaim> _uploadClaims = new();
    private readonly Dictionary<string, HashSet<string>> _qrzLogidOwners = new(StringComparer.Ordinal);
    private readonly Dictionary<string, HashSet<string>> _qrzLogidsByLocalId = new(StringComparer.Ordinal);
    private readonly Dictionary<(string, CreateSyncProvider), (string LocalId, UploadClaimResolution Resolution, string? QrzLogid, DateTimeOffset ResolvedAt)> _uploadReconciliations = new();
    private readonly SemaphoreSlim[] _uploadGuards = Enumerable.Range(0, 64).Select(static _ => new SemaphoreSlim(1, 1)).ToArray();

    /// <inheritdoc />
    public ValueTask<IDisposable?> TryAcquireUploadGuardAsync(string localId, CreateSyncProvider provider)
    {
        var semaphore = _uploadGuards[UploadGuardStripe.Get(_logbookIdentity, provider, localId)];
        return ValueTask.FromResult<IDisposable?>(semaphore.Wait(0) ? new UploadGuard(semaphore) : null);
    }

    /// <inheritdoc />
    public ValueTask<IReadOnlyList<UploadClaim>> ListUploadClaimsAsync()
    {
        lock (_lock)
        {
            return ValueTask.FromResult<IReadOnlyList<UploadClaim>>(_uploadClaims.Values.Select(CloneClaim).ToArray());
        }
    }

    /// <inheritdoc />
    public ValueTask<UploadClaim?> BeginUploadClaimAsync(QsoRecord snapshot, CreateSyncProvider provider, string? createOperationId)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        lock (_lock)
        {
            if (!_qsos.TryGetValue(snapshot.LocalId, out var current) || !UploadClaimMetadata.IsEligible(current, provider))
            {
                return ValueTask.FromResult<UploadClaim?>(null);
            }
            EnsureQrzLogidAvailableCore(current.LocalId, provider, current.QrzLogid);
            if (_uploadClaims.TryGetValue((snapshot.LocalId, provider), out var existing))
            {
                if (createOperationId is null || existing.CreateOperationId != createOperationId || existing.Revision != createOperationId ||
                    !_createOperations.TryGetValue(createOperationId, out var operation) ||
                    (provider == CreateSyncProvider.Qrz ? operation.QrzSyncState : operation.LotwSyncState) != 2)
                {
                    return ValueTask.FromResult<UploadClaim?>(null);
                }
                existing = existing with { AttemptedQso = current.Clone() };
                _uploadClaims[(snapshot.LocalId, provider)] = existing;
                return ValueTask.FromResult<UploadClaim?>(CloneClaim(existing));
            }
            if (createOperationId is not null)
            {
                return ValueTask.FromResult<UploadClaim?>(null);
            }
            var claim = InsertUploadClaimCore(current, provider, Guid.NewGuid().ToString(), null);
            return ValueTask.FromResult<UploadClaim?>(CloneClaim(claim));
        }
    }

    /// <inheritdoc />
    public ValueTask CompleteUploadClaimAsync(UploadClaim claim, string? qrzLogid)
    {
        ArgumentNullException.ThrowIfNull(claim);
        lock (_lock)
        {
            var current = GetMatchingClaimCore(claim);
            if (_qrzDeleteAttempts.ContainsKey(claim.LocalId))
            {
                throw new InvalidOperationException("QRZ deletion status is unknown. Retry QRZ sync before changing this QSO.");
            }
            if (!_qsos.TryGetValue(claim.LocalId, out var qso))
            {
                throw new InvalidOperationException("The local QSO is unavailable.");
            }
            EnsureQrzLogidAvailableCore(current.LocalId, current.Provider, qrzLogid);
            UploadClaimMetadata.Apply(qso, current, qrzLogid);
            UpdateQrzLogidIndexCore(qso.LocalId, qso);
            SetClaimOperationStateCore(current, 3);
            _uploadClaims.Remove((claim.LocalId, claim.Provider));
        }
        return default;
    }

    /// <inheritdoc />
    public ValueTask FailUnsentLotwUploadAsync(UploadClaim claim)
    {
        ArgumentNullException.ThrowIfNull(claim);
        lock (_lock)
        {
            var stored = GetMatchingClaimCore(claim);
            if (stored.Provider != CreateSyncProvider.Lotw ||
                (stored.CreateOperationId is { } id &&
                    (!_createOperations.TryGetValue(id, out var operation) || operation.LotwSyncState != 2)))
            {
                throw new InvalidOperationException("Expected a pending LoTW upload.");
            }
            if (_qsos.TryGetValue(stored.LocalId, out var qso) && UploadClaimMetadata.IsEligible(qso, stored.Provider))
            {
                qso.LotwSyncStatus = LotwSyncStatus.Failed;
            }
            SetClaimOperationStateCore(stored, 4);
            _uploadClaims.Remove((stored.LocalId, stored.Provider));
        }
        return default;
    }

    /// <inheritdoc />
    public ValueTask ResolveUploadClaimAsync(string expectedIdentity, UploadClaim claim, UploadClaimResolution resolution, string? qrzLogid)
    {
        ArgumentNullException.ThrowIfNull(claim);
        lock (_lock)
        {
            if (_logbookIdentity != expectedIdentity)
            {
                throw new LogbookIdentityMismatchException();
            }
            var current = GetMatchingClaimCore(claim);
            if (_qrzDeleteAttempts.ContainsKey(claim.LocalId))
            {
                throw new InvalidOperationException("QRZ deletion status is unknown. Retry QRZ sync before changing this QSO.");
            }
            if (!_qsos.TryGetValue(claim.LocalId, out var qso))
            {
                throw new InvalidOperationException("The local QSO is unavailable.");
            }
            if (resolution == UploadClaimResolution.AlreadyUploaded)
            {
                EnsureQrzLogidAvailableCore(current.LocalId, current.Provider, qrzLogid);
                UploadClaimMetadata.Apply(qso, current, qrzLogid);
                UpdateQrzLogidIndexCore(qso.LocalId, qso);
            }
            else if (resolution != UploadClaimResolution.VerifiedNotUploadedAllowRetry)
            {
                throw new ArgumentOutOfRangeException(nameof(resolution));
            }
            else if (current.Provider == CreateSyncProvider.Qrz && qso.DeletedAt is not null &&
                !UploadClaimMetadata.HasAnyQrzLogid(qso))
            {
                qso.PendingRemoteDelete = false;
            }
            SetClaimOperationStateCore(current, resolution == UploadClaimResolution.AlreadyUploaded ? 3 : 4);
            _uploadReconciliations.Add((current.Revision, current.Provider),
                (current.LocalId, resolution, qrzLogid, DateTimeOffset.UtcNow));
            _uploadClaims.Remove((claim.LocalId, claim.Provider));
        }
        return default;
    }

    private UploadClaim InsertUploadClaimCore(QsoRecord snapshot, CreateSyncProvider provider, string revision, string? operationId)
    {
        var claim = new UploadClaim(snapshot.LocalId, provider, revision, snapshot.Clone(),
            Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow), operationId);
        _uploadClaims.Add((snapshot.LocalId, provider), claim);
        return claim;
    }

    private UploadClaim GetMatchingClaimCore(UploadClaim claim)
    {
        if (!_uploadClaims.TryGetValue((claim.LocalId, claim.Provider), out var found) || found.Revision != claim.Revision)
        {
            throw new InvalidOperationException("The upload state changed. Refresh and try again.");
        }
        return found;
    }

    private void EnsureQrzLogidAvailableCore(string localId, CreateSyncProvider provider, string? qrzLogid)
    {
        if (provider == CreateSyncProvider.Qrz && !string.IsNullOrWhiteSpace(qrzLogid) &&
            _qrzLogidOwners.TryGetValue(UploadClaimMetadata.NormalizeQrzLogid(qrzLogid), out var owners) && owners.Any(owner => owner != localId))
        {
            throw new InvalidOperationException("This QRZ log ID is linked to another QSO. Check the remote log.");
        }
    }

    private void UpdateQrzLogidIndexCore(string localId, QsoRecord? qso)
    {
        if (_qrzLogidsByLocalId.Remove(localId, out var priorIds))
        {
            foreach (var prior in priorIds)
            {
                var owners = _qrzLogidOwners[prior];
                owners.Remove(localId);
                if (owners.Count == 0)
                {
                    _qrzLogidOwners.Remove(prior);
                }
            }
        }
        if (qso is null)
        {
            return;
        }
        var ids = new HashSet<string>(StringComparer.Ordinal);
        if (!string.IsNullOrWhiteSpace(qso.QrzLogid))
        {
            ids.Add(UploadClaimMetadata.NormalizeQrzLogid(qso.QrzLogid));
        }
        else
        {
            foreach (var key in new[] { "APP_QRZLOG_LOGID", "APP_QRZ_LOGID" })
            {
                if (qso.ExtraFields.TryGetValue(key, out var value) && !string.IsNullOrEmpty(value))
                {
                    ids.Add(UploadClaimMetadata.NormalizeQrzLogid(value));
                    var trimmed = value.Trim();
                    if (trimmed.Length > 0)
                    {
                        ids.Add(UploadClaimMetadata.NormalizeQrzLogid(trimmed));
                    }
                }
            }
        }
        foreach (var id in ids)
        {
            if (!_qrzLogidOwners.TryGetValue(id, out var owners))
            {
                owners = new HashSet<string>(StringComparer.Ordinal);
                _qrzLogidOwners.Add(id, owners);
            }
            owners.Add(localId);
        }
        if (ids.Count > 0)
        {
            _qrzLogidsByLocalId.Add(localId, ids);
        }
    }

    private void ScrubUploadAuditCore(string localId)
    {
        foreach (var key in _uploadReconciliations.Where(pair => pair.Value.LocalId == localId).Select(pair => pair.Key).ToArray())
        {
            var entry = _uploadReconciliations[key];
            _uploadReconciliations[key] = (entry.LocalId, entry.Resolution, null, entry.ResolvedAt);
        }
    }

    private void SetClaimOperationStateCore(UploadClaim claim, int state)
    {
        if (claim.CreateOperationId is not null && _createOperations.TryGetValue(claim.CreateOperationId, out var op))
        {
            _createOperations[claim.CreateOperationId] = claim.Provider == CreateSyncProvider.Qrz
                ? op with { QrzSyncState = state } : op with { LotwSyncState = state };
        }
    }

    private static UploadClaim CloneClaim(UploadClaim claim) => claim with
    {
        AttemptedQso = claim.AttemptedQso.Clone(),
        AttemptedAt = claim.AttemptedAt.Clone(),
    };

#pragma warning disable CA2213 // The store owns the shared semaphore.
    private sealed class UploadGuard(SemaphoreSlim semaphore) : IDisposable
    {
        private SemaphoreSlim? _semaphore = semaphore;
        public void Dispose() => Interlocked.Exchange(ref _semaphore, null)?.Release();
    }
#pragma warning restore CA2213
}
