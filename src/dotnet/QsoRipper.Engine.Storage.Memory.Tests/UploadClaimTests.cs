using QsoRipper.Domain;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;

namespace QsoRipper.Engine.Storage.Memory.Tests;

public sealed class UploadClaimTests
{
    [Fact]
    public async Task QrzDownloadCannotMergeWhileUploadNeedsReview()
    {
        var storage = new MemoryStorage();
        var identity = await storage.GetLogbookIdentityAsync();
        var original = new QsoRecord { LocalId = "id", WorkedCallsign = "W1AW" };
        await storage.InsertQsoAsync(original);
        using var guard = await storage.TryAcquireUploadGuardAsync("id", CreateSyncProvider.Qrz);
        var claim = (await storage.BeginUploadClaimAsync(original, CreateSyncProvider.Qrz, null))!;
        var remote = original.Clone();
        remote.QrzLogid = "123";
        remote.SyncStatus = SyncStatus.Synced;
        Assert.False(await storage.UpdateQsoFromQrzIfUnchangedAsync(original, remote));
        Assert.False((await storage.GetQsoAsync("id"))!.HasQrzLogid);
        await storage.ResolveUploadClaimAsync(identity, claim, UploadClaimResolution.VerifiedNotUploadedAllowRetry, null);
        Assert.True(await storage.UpdateQsoFromQrzIfUnchangedAsync(original, remote));
    }

    [Fact]
    public async Task QrzIdIndexTracksRecordChangesAndDeletion()
    {
        var storage = new MemoryStorage();
        var other = new QsoRecord { LocalId = "other" };
        await storage.InsertQsoAsync(other);
        other.ExtraFields["APP_QRZLOG_LOGID"] = "12345";
        await storage.UpdateQsoAsync(other);
        var target = new QsoRecord { LocalId = "target" };
        await storage.InsertQsoAsync(target);
        using (var guard = await storage.TryAcquireUploadGuardAsync(target.LocalId, CreateSyncProvider.Qrz))
        {
            Assert.NotNull(guard);
            var claim = (await storage.BeginUploadClaimAsync(target, CreateSyncProvider.Qrz, null))!;
            await Assert.ThrowsAsync<InvalidOperationException>(async () => await storage.CompleteUploadClaimAsync(claim, "12345"));
            var replacement = other.Clone();
            replacement.ExtraFields.Clear();
            Assert.True(await storage.UpdateQsoIfUnchangedAsync(other, replacement));
            await storage.CompleteUploadClaimAsync(claim, "12345");
        }
        await storage.DeleteQsoAsync(target.LocalId);
        var newTarget = new QsoRecord { LocalId = "new-target" };
        await storage.InsertQsoAsync(newTarget);
        using var newGuard = await storage.TryAcquireUploadGuardAsync(newTarget.LocalId, CreateSyncProvider.Qrz);
        Assert.NotNull(newGuard);
        var newClaim = (await storage.BeginUploadClaimAsync(newTarget, CreateSyncProvider.Qrz, null))!;
        await storage.CompleteUploadClaimAsync(newClaim, "12345");
        Assert.Equal("12345", (await storage.GetQsoAsync(newTarget.LocalId))!.QrzLogid);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task MetadataPatchPreservesRemoteDeleteIntent(bool deleteRemote)
    {
        var storage = new MemoryStorage();
        var qso = new QsoRecord { LocalId = "id", WorkedCallsign = "W1AW" };
        await storage.InsertQsoAsync(qso);
        await storage.SoftDeleteQsoAsync("id", DateTimeOffset.UtcNow, deleteRemote);
        await storage.UpdateQrzSyncMetadataAsync("id", qso.UpdatedAt, "12345");
        Assert.Equal(deleteRemote, (await storage.GetQsoAsync("id"))!.PendingRemoteDelete);
    }

    [Fact]
    public async Task RepeatedDeletePreservesQueuedRemoteDeletionAndOriginalTime()
    {
        var storage = new MemoryStorage();
        await storage.InsertQsoAsync(new QsoRecord { LocalId = "id", QrzLogid = "123" });
        var originalTime = DateTimeOffset.UtcNow.AddMinutes(-1);
        await storage.SoftDeleteQsoAsync("id", originalTime, true);
        await storage.SoftDeleteQsoAsync("id", DateTimeOffset.UtcNow, false);
        var saved = (await storage.GetQsoAsync("id"))!;
        Assert.True(saved.PendingRemoteDelete);
        Assert.Equal(originalTime.ToUnixTimeSeconds(), saved.DeletedAt.Seconds);
    }

    [Theory]
    [InlineData(false, false, false)]
    [InlineData(false, true, true)]
    [InlineData(true, false, true)]
    [InlineData(true, true, false)]
    public async Task DuplicateQrzIdDoesNotResolveOrChangeEitherQso(bool manual, bool deleted, bool legacy)
    {
        var storage = new MemoryStorage();
        var identity = await storage.GetLogbookIdentityAsync();
        var other = new QsoRecord { LocalId = "other", WorkedCallsign = "W1AAA" };
        if (legacy)
        {
            other.ExtraFields["APP_QRZLOG_LOGID"] = " 12345 ";
        }
        else
        {
            other.QrzLogid = "12345";
        }
        await storage.InsertQsoAsync(other);
        if (deleted)
        {
            await storage.SoftDeleteQsoAsync(other.LocalId, DateTimeOffset.UtcNow, false);
        }
        var qso = new QsoRecord { LocalId = "target", WorkedCallsign = "W1BBB" };
        await storage.InsertQsoAsync(qso);
        using var guard = await storage.TryAcquireUploadGuardAsync(qso.LocalId, CreateSyncProvider.Qrz);
        var claim = (await storage.BeginUploadClaimAsync(qso, CreateSyncProvider.Qrz, null))!;
        var failure = await Assert.ThrowsAsync<InvalidOperationException>(async () =>
        {
            if (manual)
            {
                await storage.ResolveUploadClaimAsync(identity, claim, UploadClaimResolution.AlreadyUploaded, "12345");
            }
            else
            {
                await storage.CompleteUploadClaimAsync(claim, "12345");
            }
        });
        Assert.Contains("another QSO", failure.Message, StringComparison.Ordinal);
        Assert.Equal("W1AAA", (await storage.GetQsoAsync("other"))!.WorkedCallsign);
        Assert.False((await storage.GetQsoAsync("target"))!.HasQrzLogid);
        Assert.Equal(claim.Revision, Assert.Single(await storage.ListUploadClaimsAsync()).Revision);
        await storage.CompleteUploadClaimAsync(claim, "54321");
        Assert.Equal("54321", (await storage.GetQsoAsync("target"))!.QrzLogid);
    }

    [Fact]
    public async Task ExistingIdOnSameQsoCanCompleteUpdate()
    {
        var storage = new MemoryStorage();
        var qso = new QsoRecord { LocalId = "target", QrzLogid = "12345", SyncStatus = SyncStatus.Modified };
        await storage.InsertQsoAsync(qso);
        using var guard = await storage.TryAcquireUploadGuardAsync(qso.LocalId, CreateSyncProvider.Qrz);
        var claim = (await storage.BeginUploadClaimAsync(qso, CreateSyncProvider.Qrz, null))!;
        await storage.CompleteUploadClaimAsync(claim, "12345");
        Assert.Equal(SyncStatus.Synced, (await storage.GetQsoAsync(qso.LocalId))!.SyncStatus);
    }

    [Theory]
    [InlineData(CreateSyncProvider.Qrz)]
    [InlineData(CreateSyncProvider.Lotw)]
    public async Task StaleCandidateCannotClaimAlreadyUploadedQso(CreateSyncProvider provider)
    {
        var storage = new MemoryStorage();
        var qso = new QsoRecord { LocalId = "id", WorkedCallsign = "W1AW" };
        await storage.InsertQsoAsync(qso);
        var latest = qso.Clone();
        latest.SyncStatus = SyncStatus.Synced;
        latest.QrzLogid = "remote";
        latest.LotwSyncStatus = LotwSyncStatus.Uploaded;
        await storage.UpdateQsoAsync(latest);
        using var guard = await storage.TryAcquireUploadGuardAsync(qso.LocalId, provider);
        Assert.NotNull(guard);
        Assert.Null(await storage.BeginUploadClaimAsync(qso, provider, null));
        Assert.Empty(await storage.ListUploadClaimsAsync());
    }

    [Fact]
    public async Task CompletionPreservesLaterEditEvenWithSameTimestamp()
    {
        var storage = new MemoryStorage();
        var qso = new QsoRecord { LocalId = "id", WorkedCallsign = "W1AW" };
        await storage.InsertQsoAsync(qso);
        using var guard = await storage.TryAcquireUploadGuardAsync("id", CreateSyncProvider.Qrz);
        var claim = (await storage.BeginUploadClaimAsync(qso, CreateSyncProvider.Qrz, null))!;
        var edited = qso.Clone();
        edited.Comment = "New text";
        await storage.UpdateQsoAsync(edited);
        await storage.CompleteUploadClaimAsync(claim, "remote");
        var result = (await storage.GetQsoAsync("id"))!;
        Assert.Equal("New text", result.Comment);
        Assert.Equal(SyncStatus.Modified, result.SyncStatus);
    }
}
