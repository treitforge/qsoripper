using QsoRipper.Domain;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;

namespace QsoRipper.Engine.Storage.Memory.Tests;

public sealed class QrzDeletionTests
{
    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task LegacyQrzIdPreservesDeleteIntentWhenUploadWasNotSent(bool resolveManually)
    {
        var storage = new MemoryStorage();
        var identity = await storage.GetLogbookIdentityAsync();
        var qso = new QsoRecord { LocalId = "id" };
        qso.ExtraFields["APP_QRZLOG_LOGID"] = "123";
        await storage.InsertLogQsoOnceAsync(identity, "operation", [1], qso, 2, 1);
        Assert.True((await storage.SoftDeleteQsoWithRemoteIntentAsync("id", DateTimeOffset.UtcNow, true))!.PendingRemoteDelete);
        if (resolveManually)
        {
            var claim = Assert.Single(await storage.ListUploadClaimsAsync());
            await storage.ResolveUploadClaimAsync(identity, claim, UploadClaimResolution.VerifiedNotUploadedAllowRetry, null);
        }
        else
        {
            await storage.SetLogQsoOperationSyncAsync("operation", 4, 1, null);
        }
        Assert.True((await storage.GetQsoAsync("id"))!.PendingRemoteDelete);
    }

    [Fact]
    public async Task DefinitelyUnsentCreateClearsPendingRemoteDeletion()
    {
        var storage = new MemoryStorage();
        var identity = await storage.GetLogbookIdentityAsync();
        await storage.InsertLogQsoOnceAsync(identity, "operation", [1], new QsoRecord { LocalId = "id" }, 2, 1);
        Assert.True((await storage.SoftDeleteQsoWithRemoteIntentAsync("id", DateTimeOffset.UtcNow, true))!.PendingRemoteDelete);
        await storage.SetLogQsoOperationSyncAsync("operation", 4, 1, null);
        Assert.False((await storage.GetQsoAsync("id"))!.PendingRemoteDelete);
        Assert.Empty(await storage.ListUploadClaimsAsync());
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task DeleteIntentSurvivesPendingUploadUntilItsOutcomeIsKnown(bool uploaded)
    {
        var storage = new MemoryStorage();
        var identity = await storage.GetLogbookIdentityAsync();
        var qso = new QsoRecord { LocalId = "id" };
        await storage.InsertQsoAsync(qso);
        using var guard = await storage.TryAcquireUploadGuardAsync("id", CreateSyncProvider.Qrz);
        var claim = (await storage.BeginUploadClaimAsync(qso, CreateSyncProvider.Qrz, null))!;
        var deleted = (await storage.SoftDeleteQsoWithRemoteIntentAsync("id", DateTimeOffset.UtcNow, true))!;
        Assert.True(deleted.PendingRemoteDelete);
        await storage.ResolveUploadClaimAsync(identity, claim,
            uploaded ? UploadClaimResolution.AlreadyUploaded : UploadClaimResolution.VerifiedNotUploadedAllowRetry,
            uploaded ? "123" : null);
        var saved = (await storage.GetQsoAsync("id"))!;
        Assert.Equal(uploaded, saved.PendingRemoteDelete);
        Assert.Equal(uploaded, saved.HasQrzLogid);
    }

    [Fact]
    public async Task UnknownDeletionBlocksRestoreAndStaleWritesUntilConfirmed()
    {
        var storage = new MemoryStorage();
        var original = new QsoRecord { LocalId = "id", QrzLogid = "123", SyncStatus = SyncStatus.Synced };
        original.ExtraFields["APP_QRZLOG_LOGID"] = "123";
        original.ExtraFields["APP_QRZ_LOGID"] = "123";
        await storage.InsertQsoAsync(original);
        await storage.SoftDeleteQsoAsync("id", DateTimeOffset.UtcNow, true);
        using (var guard = await storage.TryAcquireUploadGuardAsync("id", CreateSyncProvider.Qrz))
        {
            Assert.NotNull(await storage.BeginQrzRemoteDeleteAsync("id", "123"));
            await Assert.ThrowsAsync<InvalidOperationException>(async () => await storage.RestoreQsoAsync("id"));
            Assert.False(await storage.UpdateQsoAsync(original));
        }
        await Assert.ThrowsAsync<InvalidOperationException>(async () => await storage.RestoreQsoAsync("id"));
        using (var guard = await storage.TryAcquireUploadGuardAsync("id", CreateSyncProvider.Qrz))
        {
            Assert.NotNull(await storage.BeginQrzRemoteDeleteAsync("id", "123"));
            Assert.NotNull(await storage.CompleteQrzRemoteDeleteAsync("id", "123"));
        }
        Assert.True(await storage.RestoreQsoAsync("id"));
        var saved = (await storage.GetQsoAsync("id"))!;
        Assert.False(saved.HasQrzLogid);
        Assert.Equal(SyncStatus.LocalOnly, saved.SyncStatus);
        Assert.DoesNotContain("APP_QRZLOG_LOGID", saved.ExtraFields.Keys);
        Assert.DoesNotContain("APP_QRZ_LOGID", saved.ExtraFields.Keys);
    }
}
