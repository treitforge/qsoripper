using QsoRipper.Engine.Storage;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet;

internal sealed partial class ManagedEngineState
{
    public ListUnresolvedUploadsResponse ListUnresolvedUploads(ListUnresolvedUploadsRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        var identity = NormalizeOperationUuid(request.ExpectedLogbookId, "expected_logbook_id");
        if (Sync(_storage.Logbook.GetLogbookIdentityAsync()) != identity)
        {
            throw new LogbookIdentityMismatchException();
        }
        var response = new ListUnresolvedUploadsResponse();
        foreach (var claim in Sync(_storage.Logbook.ListUploadClaimsAsync()))
        {
            using var guard = Sync(_storage.Logbook.TryAcquireUploadGuardAsync(claim.LocalId, claim.Provider));
            response.Uploads.Add(new UnresolvedUpload
            {
                LocalId = claim.LocalId,
                Provider = claim.Provider == CreateSyncProvider.Qrz ? RemoteUploadProvider.Qrz : RemoteUploadProvider.Lotw,
                Revision = claim.Revision,
                AttemptedQso = claim.AttemptedQso.Clone(),
                AttemptedAt = claim.AttemptedAt.Clone(),
                State = guard is null ? UnresolvedUploadState.InFlight : UnresolvedUploadState.Unknown,
            });
        }
        return response;
    }

    public ResolveUnresolvedUploadResponse ResolveUnresolvedUpload(ResolveUnresolvedUploadRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        var identity = NormalizeOperationUuid(request.ExpectedLogbookId, "expected_logbook_id");
        ArgumentException.ThrowIfNullOrWhiteSpace(request.LocalId);
        ArgumentException.ThrowIfNullOrWhiteSpace(request.ExpectedRevision);
        var provider = request.Provider switch
        {
            RemoteUploadProvider.Qrz => CreateSyncProvider.Qrz,
            RemoteUploadProvider.Lotw => CreateSyncProvider.Lotw,
            _ => throw new ArgumentException("A valid provider is required."),
        };
        var resolution = request.Action switch
        {
            UploadReconciliationAction.AlreadyUploaded => UploadClaimResolution.AlreadyUploaded,
            UploadReconciliationAction.VerifiedNotUploadedAllowRetry => UploadClaimResolution.VerifiedNotUploadedAllowRetry,
            _ => throw new ArgumentException("A valid reconciliation action is required."),
        };
        string? qrzLogid = null;
        if (resolution == UploadClaimResolution.AlreadyUploaded && provider == CreateSyncProvider.Qrz)
        {
            qrzLogid = request.QrzLogid.Trim();
            if (!UploadClaimMetadata.IsValidQrzLogid(qrzLogid))
            {
                throw new ArgumentException("A valid QRZ log ID is required.");
            }
        }
        else if (request.HasQrzLogid)
        {
            throw new ArgumentException("A QRZ log ID is not permitted for this action.");
        }
        if (Sync(_storage.Logbook.GetLogbookIdentityAsync()) != identity)
        {
            throw new LogbookIdentityMismatchException();
        }
        using var guard = Sync(_storage.Logbook.TryAcquireUploadGuardAsync(request.LocalId, provider))
            ?? throw new InvalidOperationException("The upload is still in progress. Try again after it ends.");
        var claim = Sync(_storage.Logbook.ListUploadClaimsAsync()).FirstOrDefault(item =>
            item.LocalId == request.LocalId && item.Provider == provider && item.Revision == request.ExpectedRevision)
            ?? throw new InvalidOperationException("The upload state changed. Refresh and try again.");
        Sync(_storage.Logbook.ResolveUploadClaimAsync(identity, claim, resolution, qrzLogid));
        return new ResolveUnresolvedUploadResponse();
    }
}
