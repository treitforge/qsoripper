using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage.Memory;

public sealed partial class MemoryStorage : IActivationStore
{
    private readonly Dictionary<string, ActivationSession> _sessions = new(StringComparer.Ordinal);
    private readonly Dictionary<string, string> _activeSessions = new(StringComparer.Ordinal);
    private readonly Dictionary<string, string> _sessionStarts = new(StringComparer.Ordinal);

    public ValueTask<ulong> CountActivationQsosAsync(string sessionId)
    {
        lock (_lock)
        {
            return ValueTask.FromResult((ulong)_qsos.Values.Count(q =>
                q.DeletedAt is null && q.HasActivationSessionId && q.ActivationSessionId == sessionId));
        }
    }

    public ValueTask<ActivationSession?> GetActiveActivationAsync(string contextId)
    {
        lock (_lock)
        {
            return ValueTask.FromResult(_activeSessions.TryGetValue(contextId, out var id) ? _sessions[id].Clone() : null);
        }
    }

    public ValueTask<ActivationSession?> GetActivationAsync(string sessionId)
    {
        lock (_lock)
        {
            return ValueTask.FromResult(_sessions.GetValueOrDefault(sessionId)?.Clone());
        }
    }

    public ValueTask<ActivationSession?> GetActivationByOperationAsync(string operationId)
    {
        lock (_lock)
        {
            return ValueTask.FromResult(_sessionStarts.TryGetValue(operationId, out var id) ? _sessions[id].Clone() : null);
        }
    }

    public ValueTask<IReadOnlyList<ActivationSession>> ListActivationsAsync(int limit, int offset)
    {
        lock (_lock)
        {
            return ValueTask.FromResult<IReadOnlyList<ActivationSession>>(_sessions.Values
                .OrderByDescending(s => s.StartedAt).ThenByDescending(s => s.SessionId, StringComparer.Ordinal)
                .Skip(offset).Take(limit).Select(s => s.Clone()).ToList());
        }
    }

    public ValueTask<bool> TryStartActivationAsync(ActivationSession session)
    {
        ArgumentNullException.ThrowIfNull(session);
        lock (_lock)
        {
            if (_sessions.ContainsKey(session.SessionId) || _sessionStarts.ContainsKey(session.StartOperationId)
                || _activeSessions.ContainsKey(session.StationContextId))
            {
                return ValueTask.FromResult(false);
            }
            _sessions.Add(session.SessionId, session.Clone());
            _sessionStarts.Add(session.StartOperationId, session.SessionId);
            _activeSessions.Add(session.StationContextId, session.SessionId);
            return ValueTask.FromResult(true);
        }
    }

    public ValueTask<bool> TryTransitionActivationAsync(ActivationSession session, ulong expectedRevision)
    {
        ArgumentNullException.ThrowIfNull(session);
        lock (_lock)
        {
            if (!_sessions.TryGetValue(session.SessionId, out var stored) || stored.Revision != expectedRevision
                || stored.StationContextId != session.StationContextId)
            {
                return ValueTask.FromResult(false);
            }
            if (session.Status == ActivationStatus.Active)
            {
                if (!_activeSessions.TryAdd(session.StationContextId, session.SessionId))
                {
                    return ValueTask.FromResult(false);
                }
            }
            else
            {
                _activeSessions.Remove(session.StationContextId);
            }
            _sessions[session.SessionId] = session.Clone();
            return ValueTask.FromResult(true);
        }
    }
}
