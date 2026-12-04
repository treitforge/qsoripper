using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage.Memory;

public sealed partial class MemoryStorage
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
            foreach (var qso in expected)
            {
                if (!_qsos.TryGetValue(qso.LocalId, out var current) || !QsoRecordEquality.AreEqual(current, qso) ||
                    _qrzDeleteAttempts.ContainsKey(qso.LocalId) || _uploadClaims.Keys.Any(key => key.Item1 == qso.LocalId))
                {
                    return ValueTask.FromResult(false);
                }
            }
            _qsos[mergedKeeper.LocalId] = mergedKeeper.Clone();
            UpdateQrzLogidIndexCore(mergedKeeper.LocalId, mergedKeeper);
            foreach (var qso in expected)
            {
                if (qso.LocalId == mergedKeeper.LocalId)
                {
                    continue;
                }
                ScrubUploadAuditCore(qso.LocalId);
                UpdateQrzLogidIndexCore(qso.LocalId, null);
                _qsos.Remove(qso.LocalId);
            }
            return ValueTask.FromResult(true);
        }
    }
}
