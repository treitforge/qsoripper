using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage.Memory;

public sealed partial class MemoryStorage
{
    private readonly Dictionary<QsoImportKey, SortedSet<string>> _importKeys = [];

    /// <inheritdoc/>
    public ValueTask<IReadOnlyList<QsoRecord>> FindImportKeyAsync(QsoImportKey key)
    {
        lock (_lock)
        {
            return ValueTask.FromResult<IReadOnlyList<QsoRecord>>(_importKeys.TryGetValue(key, out var ids)
                ? ids.Take(2).Select(id => _qsos[id].Clone()).ToArray()
                : []);
        }
    }

    private void PutQsoCore(QsoRecord qso)
    {
        if (QsoImportKey.External(qso) is { } producer && _importKeys.TryGetValue(producer, out var owners)
            && owners.Any(id => id != qso.LocalId))
        {
            throw StorageException.Duplicate("external identity", "reserved");
        }

        var stored = qso.Clone();
        ActivityReferences.Normalize(stored);
        RemoveQsoCore(stored.LocalId);
        _qsos[stored.LocalId] = stored;
        UpdateQrzLogidIndexCore(stored.LocalId, stored);
        foreach (var key in QsoImportKey.Keys(stored))
        {
            if (!_importKeys.TryGetValue(key, out var ids))
            {
                ids = new SortedSet<string>(StringComparer.Ordinal);
                _importKeys.Add(key, ids);
            }
            ids.Add(stored.LocalId);
        }
    }

    private bool RemoveQsoCore(string id)
    {
        if (!_qsos.Remove(id, out var old))
        {
            return false;
        }

        UpdateQrzLogidIndexCore(id, null);
        foreach (var key in QsoImportKey.Keys(old))
        {
            if (_importKeys.TryGetValue(key, out var ids) && ids.Remove(id) && ids.Count == 0)
            {
                _importKeys.Remove(key);
            }
        }
        return true;
    }
}
