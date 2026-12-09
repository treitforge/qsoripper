using QsoRipper.Domain;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class ManagedUploadReconciliationTests
{
    [Fact]
    public async Task OperatorCanResolveOnlyTheMatchingInactiveUpload()
    {
        var storage = new MemoryStorage();
        var path = Path.Combine(Path.GetTempPath(), "qso-reconcile-" + Guid.NewGuid().ToString("N"), "config.toml");
        var state = new ManagedEngineState(path, storage);
        var identity = state.GetLogbookIdentity().LogbookId;
        var qso = new QsoRecord { LocalId = "id", WorkedCallsign = "W1AW" };
        await storage.InsertQsoAsync(qso);
        using var guard = await storage.TryAcquireUploadGuardAsync(qso.LocalId, CreateSyncProvider.Qrz);
        var claim = (await storage.BeginUploadClaimAsync(qso, CreateSyncProvider.Qrz, null))!;
        var listing = state.ListUnresolvedUploads(new ListUnresolvedUploadsRequest { ExpectedLogbookId = identity });
        var item = Assert.Single(listing.Uploads);
        Assert.Equal(UnresolvedUploadState.InFlight, item.State);
        var request = new ResolveUnresolvedUploadRequest
        {
            ExpectedLogbookId = identity,
            LocalId = qso.LocalId,
            Provider = RemoteUploadProvider.Qrz,
            ExpectedRevision = claim.Revision,
            Action = UploadReconciliationAction.AlreadyUploaded,
            QrzLogid = "1234",
        };
        Assert.Throws<InvalidOperationException>(() => state.ResolveUnresolvedUpload(request));
        guard!.Dispose();
        item = Assert.Single(state.ListUnresolvedUploads(new ListUnresolvedUploadsRequest { ExpectedLogbookId = identity }).Uploads);
        Assert.Equal(UnresolvedUploadState.Unknown, item.State);
        request.QrzLogid = "1234,REPLACE";
        Assert.Throws<ArgumentException>(() => state.ResolveUnresolvedUpload(request));
        request.QrzLogid = "1234";
        state.ResolveUnresolvedUpload(request);
        Assert.Empty(state.ListUnresolvedUploads(new ListUnresolvedUploadsRequest { ExpectedLogbookId = identity }).Uploads);
        Assert.Equal("1234", (await storage.GetQsoAsync("id"))!.QrzLogid);
        Assert.Throws<InvalidOperationException>(() => state.ResolveUnresolvedUpload(request));
    }
}
