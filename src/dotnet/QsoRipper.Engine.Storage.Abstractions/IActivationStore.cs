using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage;

/// <summary>Atomic session writes and indexed retrieval for one logbook.</summary>
public interface IActivationStore
{
    ValueTask<ulong> CountActivationQsosAsync(string sessionId);
    ValueTask<ActivationSession?> GetActiveActivationAsync(string contextId);
    ValueTask<ActivationSession?> GetActivationAsync(string sessionId);
    ValueTask<ActivationSession?> GetActivationByOperationAsync(string operationId);
    ValueTask<IReadOnlyList<ActivationSession>> ListActivationsAsync(int limit, int offset);

    /// <summary>Return false on an existing ID, operation, or active context.</summary>
    ValueTask<bool> TryStartActivationAsync(ActivationSession session);

    /// <summary>Return false if the revision changed or another session owns the context.</summary>
    ValueTask<bool> TryTransitionActivationAsync(ActivationSession session, ulong expectedRevision);
}
