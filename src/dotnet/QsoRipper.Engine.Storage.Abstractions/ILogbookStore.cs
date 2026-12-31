using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage;

/// <summary>
/// Stores QSO records, provides query/filter/pagination, and tracks sync metadata.
/// </summary>
public interface ILogbookStore
{
    /// <summary>Gets the identity of this logbook.</summary>
    ValueTask<string> GetLogbookIdentityAsync() => throw new NotSupportedException();

    /// <summary>Gets the stored result for a create operation.</summary>
    ValueTask<LogQsoOperation?> GetLogQsoOperationAsync(string operationId) => throw new NotSupportedException();

    /// <summary>Checks for a pending or unknown create sync for a QSO and provider.</summary>
    ValueTask<bool> HasUnresolvedCreateSyncAsync(string localId, CreateSyncProvider provider)
        => throw new NotSupportedException();

    /// <summary>Attempts to acquire the cross-engine upload guard for a QSO and provider.</summary>
    ValueTask<IDisposable?> TryAcquireUploadGuardAsync(string localId, CreateSyncProvider provider)
        => throw new NotSupportedException();

    /// <summary>Gets all unresolved uploads, including pending create operations.</summary>
    ValueTask<IReadOnlyList<UploadClaim>> ListUploadClaimsAsync() => throw new NotSupportedException();

    /// <summary>Creates or validates a claim while the caller holds the upload guard.</summary>
    ValueTask<UploadClaim?> BeginUploadClaimAsync(QsoRecord snapshot, CreateSyncProvider provider, string? createOperationId)
        => throw new NotSupportedException();

    /// <summary>Records an accepted upload and releases its claim in one transaction.</summary>
    ValueTask CompleteUploadClaimAsync(UploadClaim claim, string? qrzLogid) => throw new NotSupportedException();

    /// <summary>Releases a LoTW claim only when the signer processed no contacts.</summary>
    ValueTask FailUnsentLotwUploadAsync(UploadClaim claim) => throw new NotSupportedException();

    /// <summary>Resolves a claim and records the operator decision in one transaction.</summary>
    ValueTask ResolveUploadClaimAsync(string expectedIdentity, UploadClaim claim, UploadClaimResolution resolution, string? qrzLogid)
        => throw new NotSupportedException();

    /// <summary>Records a remote deletion attempt while the caller holds the QRZ upload guard.</summary>
    ValueTask<QsoRecord?> BeginQrzRemoteDeleteAsync(string localId, string expectedLogid)
        => throw new NotSupportedException();

    /// <summary>Finishes a confirmed remote deletion while the caller holds the QRZ upload guard.</summary>
    ValueTask<QsoRecord?> CompleteQrzRemoteDeleteAsync(string localId, string expectedLogid)
        => throw new NotSupportedException();

    /// <summary>Purges a deleted QSO only if its complete record is unchanged.</summary>
    ValueTask<bool> PurgeDeletedQsoIfUnchangedAsync(QsoRecord expected)
        => throw new NotSupportedException();

    /// <summary>Soft-deletes a QSO and derives the QRZ intent from its current state atomically.</summary>
    ValueTask<QsoRecord?> SoftDeleteQsoWithRemoteIntentAsync(string localId, DateTimeOffset deletedAt, bool deleteFromQrz)
        => throw new NotSupportedException();

    /// <summary>Backfills or merges duplicate QRZ rows in one journal-aware storage operation.</summary>
    ValueTask<bool> RepairDuplicateQrzGroupAsync(IReadOnlyList<QsoRecord> expected, QsoRecord mergedKeeper)
        => throw new NotSupportedException();

    /// <summary>Atomically inserts a QSO and its create operation, or returns an existing operation.</summary>
    ValueTask<LogQsoOnceInsertResult> InsertLogQsoOnceAsync(
        string expectedIdentity, string operationId, byte[] requestDigest, QsoRecord proposed,
        int initialQrzState, int initialLotwState) => throw new NotSupportedException();

    /// <summary>Atomically records a rejection or returns an existing operation.</summary>
    ValueTask<LogQsoOperation> RejectLogQsoOnceAsync(
        string expectedIdentity, string operationId, byte[] requestDigest) => throw new NotSupportedException();

    /// <summary>Stores the result of requested synchronization.</summary>
    ValueTask SetLogQsoOperationSyncAsync(string operationId, int qrzState, int lotwState, string? qrzLogid)
        => throw new NotSupportedException();

    /// <summary>Inserts a new QSO record. Throws <see cref="StorageException"/> on duplicate LocalId.</summary>
    ValueTask InsertQsoAsync(QsoRecord qso);

    /// <summary>Replaces an existing QSO record identified by <see cref="QsoRecord.LocalId"/>.</summary>
    /// <returns><c>true</c> if the record was found and updated; <c>false</c> if not found.</returns>
    ValueTask<bool> UpdateQsoAsync(QsoRecord qso);

    /// <summary>
    /// Replaces a QSO only when its persisted record still matches
    /// <paramref name="expected"/>.
    /// </summary>
    /// <returns><c>true</c> when the unchanged row was replaced; otherwise <c>false</c>.</returns>
    ValueTask<bool> UpdateQsoIfUnchangedAsync(QsoRecord expected, QsoRecord replacement);

    /// <summary>Applies a QRZ download only if the QSO is unchanged and has no unresolved QRZ upload.</summary>
    ValueTask<bool> UpdateQsoFromQrzIfUnchangedAsync(QsoRecord expected, QsoRecord replacement)
        => throw new NotSupportedException();

    /// <summary>
    /// Atomically records QRZ upload metadata without replacing operator-owned fields.
    /// A row edited after <paramref name="expectedUpdatedAt"/> remains modified.
    /// </summary>
    ValueTask<QsoRecord?> UpdateQrzSyncMetadataAsync(
        string localId,
        Google.Protobuf.WellKnownTypes.Timestamp? expectedUpdatedAt,
        string qrzLogid);

    /// <summary>Deletes a QSO record by its local identifier.</summary>
    /// <returns><c>true</c> if the record was found and deleted; <c>false</c> if not found.</returns>
    ValueTask<bool> DeleteQsoAsync(string localId);

    /// <summary>
    /// Soft-deletes a QSO by setting its tombstone (<c>DeletedAt</c>) and optionally
    /// queueing it for remote QRZ delete on the next sync. The row remains in the
    /// table so it can be restored.
    /// </summary>
    /// <param name="localId">Local identifier of the QSO to soft-delete.</param>
    /// <param name="deletedAt">Wall-clock tombstone time recorded on the row.</param>
    /// <param name="pendingRemoteDelete">When <c>true</c>, mark the row for QRZ removal on the next sync.</param>
    /// <returns><c>true</c> if the record was found and updated; <c>false</c> if not found.</returns>
    ValueTask<bool> SoftDeleteQsoAsync(string localId, DateTimeOffset deletedAt, bool pendingRemoteDelete);

    /// <summary>
    /// Restores a previously soft-deleted QSO, clearing both the tombstone and
    /// the pending-remote-delete flag.
    /// </summary>
    /// <param name="localId">Local identifier of the QSO to restore.</param>
    /// <returns><c>true</c> if the record was found and restored; <c>false</c> if not found.</returns>
    ValueTask<bool> RestoreQsoAsync(string localId);

    /// <summary>Retrieves a single QSO record by its local identifier, or <c>null</c> if not found.</summary>
    ValueTask<QsoRecord?> GetQsoAsync(string localId);

    /// <summary>Queries QSO records with optional filters, sorting, and pagination.</summary>
    ValueTask<IReadOnlyList<QsoRecord>> ListQsosAsync(QsoListQuery query);

    /// <summary>Include deleted rows. Two matches identify an ambiguous legacy key.</summary>
    async ValueTask<IReadOnlyList<QsoRecord>> FindImportKeyAsync(QsoImportKey key)
    {
        var rows = await ListQsosAsync(new QsoListQuery { DeletedFilter = DeletedRecordsFilter.All }).ConfigureAwait(false);
        return rows.Where(q => QsoImportKey.Keys(q).Contains(key)).Take(2).ToArray();
    }

    /// <summary>
    /// Returns prior QSOs with a worked callsign (exact match, case-insensitive),
    /// excluding soft-deleted rows. Results are ordered most-recent-first and
    /// capped at <paramref name="limit"/>; the returned <see cref="QsoHistoryPage.Total"/>
    /// reflects the unbounded active-row count regardless of the limit. A
    /// <paramref name="limit"/> of zero returns no entries but still populates
    /// <see cref="QsoHistoryPage.Total"/>.
    /// </summary>
    ValueTask<QsoHistoryPage> ListQsoHistoryAsync(string workedCallsign, int limit);

    /// <summary>Returns aggregate counts for the logbook.</summary>
    ValueTask<LogbookCounts> GetCountsAsync();

    /// <summary>
    /// Permanently removes soft-deleted QSO records from storage.
    /// </summary>
    /// <param name="localIds">When non-null, restricts purging to these local IDs only.</param>
    /// <param name="olderThan">When set, only purges rows whose <c>DeletedAt</c> is at or before this time.</param>
    /// <returns>The number of records permanently removed.</returns>
    ValueTask<int> PurgeDeletedQsosAsync(IReadOnlyList<string>? localIds, DateTimeOffset? olderThan);

    /// <summary>Retrieves the current sync metadata.</summary>
    ValueTask<SyncMetadata> GetSyncMetadataAsync();

    /// <summary>Creates or updates the sync metadata.</summary>
    ValueTask UpsertSyncMetadataAsync(SyncMetadata metadata);

    /// <summary>Save one provider's fields without replacing another provider's progress.</summary>
    ValueTask UpdateProviderMetadataAsync(CreateSyncProvider provider, SyncMetadata metadata) =>
        throw new NotSupportedException("This logbook cannot save metadata for one provider.");
}
