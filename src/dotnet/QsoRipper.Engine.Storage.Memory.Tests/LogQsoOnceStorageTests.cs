using QsoRipper.Domain;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;

namespace QsoRipper.Engine.Storage.Memory.Tests;

public sealed class LogQsoOnceStorageTests
{
    [Fact]
    public async Task UnresolvedSyncRetainsAllOperationsWhenLocalIdIsReused()
    {
        var storage = new MemoryStorage();
        var identity = await storage.GetLogbookIdentityAsync();
        var qso = new QsoRecord { LocalId = "id" };

        await storage.InsertLogQsoOnceAsync(identity, "first", [1], qso, 2, 1);
        await Assert.ThrowsAsync<InvalidOperationException>(async () => await storage.DeleteQsoAsync("id"));
        var firstClaim = Assert.Single(await storage.ListUploadClaimsAsync());
        await storage.ResolveUploadClaimAsync(identity, firstClaim, UploadClaimResolution.VerifiedNotUploadedAllowRetry, null);
        await storage.DeleteQsoAsync("id");
        await storage.InsertLogQsoOnceAsync(identity, "second", [2], qso, 3, 5);
        await storage.RejectLogQsoOnceAsync(identity, "rejected", [3]);

        Assert.False(await storage.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Qrz));
        Assert.True(await storage.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Lotw));

        await storage.SetLogQsoOperationSyncAsync("first", 3, 1, null);
        Assert.False(await storage.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Qrz));
        Assert.True(await storage.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Lotw));

        var secondClaim = Assert.Single(await storage.ListUploadClaimsAsync());
        await storage.ResolveUploadClaimAsync(identity, secondClaim, UploadClaimResolution.VerifiedNotUploadedAllowRetry, null);
        Assert.False(await storage.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Lotw));
        Assert.False(await storage.HasUnresolvedCreateSyncAsync("other", CreateSyncProvider.Qrz));
    }

    [Fact]
    public async Task UnresolvedSyncIsScopedToQsoAndProvider()
    {
        var storage = new MemoryStorage();
        var identity = await storage.GetLogbookIdentityAsync();
        await storage.InsertLogQsoOnceAsync(identity, "op", [1], new QsoRecord { LocalId = "id" }, 2, 2);
        Assert.True(await storage.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Qrz));
        Assert.True(await storage.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Lotw));
        Assert.False(await storage.HasUnresolvedCreateSyncAsync("other", CreateSyncProvider.Qrz));
        var qrzClaim = (await storage.ListUploadClaimsAsync()).Single(claim => claim.Provider == CreateSyncProvider.Qrz);
        await storage.CompleteUploadClaimAsync(qrzClaim, "remote");
        await storage.SetLogQsoOperationSyncAsync("op", 3, 5, null);
        Assert.False(await storage.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Qrz));
        Assert.True(await storage.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Lotw));
        var lotwClaim = Assert.Single(await storage.ListUploadClaimsAsync());
        await storage.ResolveUploadClaimAsync(identity, lotwClaim, UploadClaimResolution.VerifiedNotUploadedAllowRetry, null);
        Assert.False(await storage.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Lotw));
    }
    [Fact]
    public async Task CreateReplayAndPurgeRetainOperation()
    {
        var storage = new MemoryStorage();
        var identity = await storage.GetLogbookIdentityAsync();
        var digest = new byte[] { 1, 2, 3 };
        var original = new QsoRecord { LocalId = "qso-1", WorkedCallsign = "K1ABC" };
        var first = await storage.InsertLogQsoOnceAsync(identity, "op-1", digest, original, 2, 1);
        var replay = await storage.InsertLogQsoOnceAsync(identity, "op-1", digest,
            new QsoRecord { LocalId = "qso-2" }, 2, 1);
        Assert.True(first.Inserted);
        Assert.False(replay.Inserted);
        Assert.Equal("qso-1", replay.Operation.LocalId);
        Assert.Equal("K1ABC", replay.Operation.Qso!.WorkedCallsign);

        await Assert.ThrowsAsync<LogQsoOperationMismatchException>(async () =>
            await storage.InsertLogQsoOnceAsync(identity, "op-1", [9], original, 2, 1));
        await Assert.ThrowsAsync<LogbookIdentityMismatchException>(async () =>
            await storage.InsertLogQsoOnceAsync("other", "op-2", digest, original, 2, 1));
        var claim = Assert.Single(await storage.ListUploadClaimsAsync());
        await storage.CompleteUploadClaimAsync(claim, "remote");
        await storage.SoftDeleteQsoAsync("qso-1", DateTimeOffset.UtcNow, false);
        Assert.NotNull((await storage.GetLogQsoOperationAsync("op-1"))!.Qso!.DeletedAt);
        await storage.PurgeDeletedQsosAsync(["qso-1"], null);
        var afterPurge = await storage.GetLogQsoOperationAsync("op-1");
        Assert.NotNull(afterPurge);
        Assert.Null(afterPurge.Qso);
        Assert.Null(afterPurge.QrzLogid);
        Assert.False((await storage.InsertLogQsoOnceAsync(identity, "op-1", digest, original, 2, 1)).Inserted);
    }
}
