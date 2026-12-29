using QsoRipper.Domain;
using QsoRipper.Engine.Storage;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet;

internal sealed class ActivationConflictException : InvalidOperationException
{
    public ActivationConflictException() : base("An activation already uses this station context or start operation ID.") { }
    public ActivationConflictException(string message) : base(message) { }
    public ActivationConflictException(string message, Exception innerException) : base(message, innerException) { }
}

internal sealed class ActivationChangedException : InvalidOperationException
{
    public ActivationChangedException() : base("The activation or contact changed. Read it again before retrying.") { }
    public ActivationChangedException(string message) : base(message) { }
    public ActivationChangedException(string message, Exception innerException) : base(message, innerException) { }
}

internal sealed partial class ManagedEngineState
{
    private IActivationStore Sessions => _storage.Logbook as IActivationStore
        ?? throw new InvalidOperationException("This logbook does not support activations.");

    private ActivationSession? ActiveActivationNoLock()
    {
        if (GetBaseProfileNoLock() is not { } profile || _storage.Logbook is not IActivationStore store)
        {
            return null;
        }
        return Sync(store.GetActiveActivationAsync(ActivationRules.ContextId(profile)));
    }

    internal GetActiveActivationResponse GetActiveActivation()
    {
        lock (_gate)
        {
            var session = ActiveActivationNoLock();
            return session is null ? new() : new()
            {
                Session = session,
                QsoCount = Sync(Sessions.CountActivationQsosAsync(session.SessionId)),
            };
        }
    }

    internal GetActivationResponse GetActivationDetails(string id)
    {
        lock (_gate)
        {
            var session = GetActivation(id);
            return new() { Session = session, QsoCount = Sync(Sessions.CountActivationQsosAsync(session.SessionId)) };
        }
    }

    internal ActivationSession GetActivation(string sessionId) =>
        Sync(Sessions.GetActivationAsync(ActivationRules.Id(sessionId))) ?? throw new KeyNotFoundException();

    internal IReadOnlyList<ActivationSession> ListActivations(int limit, int offset) =>
        Sync(Sessions.ListActivationsAsync(limit, offset));

    internal ActivationSession StartActivation(StartActivationRequest request, ActivityLocation? site)
    {
        lock (_gate)
        {
            var profile = GetBaseProfileNoLock() ?? throw new NoActiveStationProfileException();
            var session = ActivationRules.Create(profile, request, site);
            if (!Sync(Sessions.TryStartActivationAsync(session)))
            {
                // A retry must return the original snapshot even if the catalog has changed.
                var prior = Sync(Sessions.GetActivationByOperationAsync(request.OperationId));
                if (prior is null || prior.StationContextId != session.StationContextId
                    || prior.Program != session.Program || !prior.References.Equals(session.References)
                    || prior.Notes != session.Notes)
                {
                    throw new ActivationConflictException();
                }
                session = prior;
            }
            if (session.Status == ActivationStatus.Active)
            {
                _activity = null;
            }
            return session;
        }
    }

    internal ActivationSession TransitionActivation(string id, ulong revision, bool resume)
    {
        lock (_gate)
        {
            var profile = GetBaseProfileNoLock() ?? throw new NoActiveStationProfileException();
            if (revision is 0 or >= long.MaxValue)
            {
                throw new ArgumentException("Specify a valid expected revision.");
            }
            var session = GetActivation(id);
            if (session.StationContextId != ActivationRules.ContextId(profile))
            {
                throw new InvalidOperationException("Select the original station context.");
            }
            var target = resume ? ActivationStatus.Active : ActivationStatus.Closed;
            if (session.Status == target && (session.Revision == revision || session.Revision == revision + 1))
            {
                return session;
            }
            if (session.Revision != revision)
            { throw new ActivationChangedException(); }
            session.Status = target;
            session.Revision++;
            session.UpdatedAt = ActivationRules.Now();
            session.EndedAt = resume ? null : session.UpdatedAt.Clone();
            if (!Sync(Sessions.TryTransitionActivationAsync(session, revision)))
            {
                session = GetActivation(id);
                if (session.Revision == revision)
                { throw new ActivationConflictException(); }
                if (session.Revision != revision + 1 || session.Status != target)
                { throw new ActivationChangedException(); }
            }
            if (resume)
            { _activity = null; }
            return session;
        }
    }

    private void RetainActivation(QsoRecord current, QsoRecord replacement, bool importing)
    {
        if (!current.HasActivationSessionId)
        {
            replacement.ClearActivationSessionId();
            return;
        }
        replacement.ActivationSessionId = current.ActivationSessionId;
        if (current.MyPotaRefs.Equals(replacement.MyPotaRefs) && current.MySotaRef == replacement.MySotaRef)
        {
            return;
        }
        ActivationRules.Link(replacement, GetActivation(current.ActivationSessionId), replace: importing);
    }

    internal QsoRecord SetQsoActivation(SetQsoActivationRequest request)
    {
        var localId = request.LocalId.Trim();
        if (localId.Length == 0)
        { throw new ArgumentException("Specify the QSO local ID."); }
        var expected = request.HasExpectedSessionId ? ActivationRules.Id(request.ExpectedSessionId) : "";
        var wanted = request.HasSessionId ? ActivationRules.Id(request.SessionId) : "";
        lock (_gate)
        {
            var original = Sync(_storage.Logbook.GetQsoAsync(localId)) ?? throw new KeyNotFoundException();
            if (original.DeletedAt is not null)
            { throw new InvalidOperationException("Restore the QSO first."); }
            if (original.ActivationSessionId == wanted)
            { return original; }
            if (original.ActivationSessionId != expected)
            { throw new ActivationChangedException(); }
            var updated = original.Clone();
            if (request.HasSessionId)
            {
                var session = GetActivation(wanted);
                if (!string.Equals(session.StationSnapshot.StationCallsign, original.StationCallsign.Trim(), StringComparison.OrdinalIgnoreCase))
                {
                    throw new InvalidOperationException("The QSO belongs to a different station.");
                }
                ActivationRules.Link(updated, session, request.ReplaceLocalReferences);
            }
            else
            {
                updated.ClearActivationSessionId();
            }

            // Membership is private. Only changes to ADIF fields affect remote sync state.
            if (!updated.MyPotaRefs.Equals(original.MyPotaRefs) || updated.MySotaRef != original.MySotaRef)
            {
                if (updated.SyncStatus == SyncStatus.Synced)
                { updated.SyncStatus = SyncStatus.Modified; }
                if (updated.LotwSyncStatus is LotwSyncStatus.Uploaded or LotwSyncStatus.Confirmed)
                {
                    updated.LotwSyncStatus = LotwSyncStatus.Modified;
                }
            }
            updated.UpdatedAt = ActivationRules.Now();
            if (!Sync(_storage.Logbook.UpdateQsoIfUnchangedAsync(original, updated)))
            {
                throw new ActivationChangedException();
            }
            return updated;
        }
    }

    internal IReadOnlyList<QsoRecord> ActivationQsos(string id, int? limit, int offset, bool includeDeleted)
    {
        var session = GetActivation(id);
        return Sync(_storage.Logbook.ListQsosAsync(new QsoListQuery
        {
            ActivationSessionId = session.SessionId,
            Limit = limit,
            Offset = offset,
            DeletedFilter = includeDeleted ? Storage.DeletedRecordsFilter.All : Storage.DeletedRecordsFilter.ActiveOnly,
            Sort = Storage.QsoSortOrder.OldestFirst,
        }));
    }
}
