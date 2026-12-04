namespace QsoRipper.Engine.Storage;

/// <summary>Coordinates uploads with a bounded set of locks.</summary>
public sealed class QsoUploadLocks
{
    private readonly SemaphoreSlim[] _locks = Enumerable.Range(0, 1024)
        .Select(static _ => new SemaphoreSlim(1, 1)).ToArray();

    /// <summary>Gets the lock for one QSO.</summary>
    public SemaphoreSlim Get(string localId) => _locks[Index(localId)];

    /// <summary>Gets distinct locks in a consistent order for a batch.</summary>
    public IReadOnlyList<SemaphoreSlim> GetBatch(IEnumerable<string> localIds) =>
        localIds.Select(Index).Distinct().Order().Select(index => _locks[index]).ToArray();

    private int Index(string localId) => (StringComparer.Ordinal.GetHashCode(localId) & int.MaxValue) % _locks.Length;
}
