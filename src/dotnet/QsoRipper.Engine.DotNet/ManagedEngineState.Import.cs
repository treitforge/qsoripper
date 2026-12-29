using System.Globalization;
using QsoRipper.Domain;
using QsoRipper.Engine.DotNet.Wsjtx;
using QsoRipper.Engine.Storage;

namespace QsoRipper.Engine.DotNet;

internal sealed partial class ManagedEngineState
{
    internal const string ImportConflict = "Import identity conflict. The engine skipped the record.";

    // Keep the original Rust v1 representation so both engines can read old logbooks.
    private static string ImportFingerprint(QsoRecord qso)
    {
#pragma warning disable CS0612 // The v1 fingerprint includes both frequency fields.
        return string.Join('\u001f',
            "v1", qso.StationCallsign.Trim().ToUpperInvariant(), qso.WorkedCallsign.Trim().ToUpperInvariant(),
            qso.UtcTimestamp is { } time ? FormattableString.Invariant($"{time.Seconds}.{time.Nanos:D9}") : "",
            ((int)qso.Band).ToString(CultureInfo.InvariantCulture), ((int)qso.Mode).ToString(CultureInfo.InvariantCulture),
            qso.Submode.Trim().ToUpperInvariant(),
            qso.HasFrequencyHz ? qso.FrequencyHz.ToString(CultureInfo.InvariantCulture) : "",
            qso.HasFrequencyKhz ? qso.FrequencyKhz.ToString(CultureInfo.InvariantCulture) : "");
#pragma warning restore CS0612
    }

    private (QsoRecord? Match, string? Skip) FindImportMatch(QsoRecord candidate)
    {
        QsoRecord? existing = null;
        foreach (var key in QsoImportKey.Keys(candidate))
        {
            var matches = Sync(_storage.Logbook.FindImportKeyAsync(key));
            if (matches.Count > 1)
            {
                return (null, ImportConflict);
            }
            if (matches.Count == 1)
            {
                existing = matches[0];
                break;
            }
        }

        if (existing is null)
        {
            var time = candidate.UtcTimestamp.ToDateTimeOffset();
            var rows = Sync(_storage.Logbook.ListQsosAsync(new QsoListQuery
            {
                DeletedFilter = Storage.DeletedRecordsFilter.All,
                After = time > DateTimeOffset.MinValue.AddMinutes(1) ? time.AddSeconds(-59) : null,
                Before = time < DateTimeOffset.MaxValue.AddMinutes(-1) ? time.AddSeconds(59) : null,
                CallsignFilter = candidate.WorkedCallsign,
            }));
            existing = rows.FirstOrDefault(row => ManagedQsoParity.QsosMatchForDuplicate(row, candidate));
        }
        if (existing is null)
        {
            return (null, null);
        }
        if (QsoImportKey.External(existing) is { } previous && QsoImportKey.External(candidate) is { } incoming
            && previous != incoming)
        {
            return (null, ImportConflict);
        }
        if (existing.DeletedAt is not null)
        {
            return (null, "duplicate skipped because the existing QSO is in trash.");
        }
        if (QsoImportKey.Fingerprint(existing) == QsoImportKey.Fingerprint(candidate)
            && ImportFingerprint(existing) != ImportFingerprint(candidate))
        {
            return (null, "duplicate skipped because the local contact changed.");
        }
        return ManagedQsoParity.QsosMatchForDuplicate(existing, candidate) ? (existing, null) : (null, ImportConflict);
    }

    private (QsoRecord? Updated, string? Skip) RefreshImport(
        QsoRecord existing, QsoRecord qso, string? source, DateTimeOffset importedAt)
    {
        for (var attempt = 0; attempt < 8; attempt++)
        {
            var current = Sync(_storage.Logbook.GetQsoAsync(existing.LocalId));
            if (current is null || current.DeletedAt is not null || !HasSameImportIdentity(existing, current))
            {
                break;
            }

            var import = qso.Clone();
            if (!string.IsNullOrWhiteSpace(source))
            {
                var newDiagnostic = WsjtxImportDiagnostic.Create(source, import, importedAt);
                var diagnostic = WsjtxImportDiagnostic.Resolve(current, newDiagnostic);
                if (string.IsNullOrWhiteSpace(import.Notes) && current.HasNotes)
                {
                    import.Notes = current.Notes;
                }
                WsjtxImportDiagnostic.Apply(import, diagnostic);
            }

            var replacement = ManagedQsoParity.MergeQsoForRefresh(current, import);
            RetainActivation(current, replacement, importing: true);
            QsoImportKey.RetainOriginal(current, replacement);
            var updatedAt = replacement.UpdatedAt;
            replacement.UpdatedAt = current.UpdatedAt;
            if (QsoRecordEquality.AreEqual(current, replacement))
            {
                return (null, "duplicate skipped because the import data did not change it.");
            }

            replacement.UpdatedAt = updatedAt;
            replacement.SyncStatus = current.SyncStatus == SyncStatus.Synced ? SyncStatus.Modified : current.SyncStatus;
            replacement.LotwSyncStatus = current.LotwSyncStatus is LotwSyncStatus.Uploaded or LotwSyncStatus.Confirmed
                ? LotwSyncStatus.Modified : current.LotwSyncStatus;
            if (Sync(_storage.Logbook.UpdateQsoIfUnchangedAsync(current, replacement)))
            {
                return (replacement, null);
            }
        }
        return (null, "refresh skipped because the existing QSO changed or is unavailable.");
    }
}
