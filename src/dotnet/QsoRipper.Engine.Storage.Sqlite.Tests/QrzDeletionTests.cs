using Microsoft.Data.Sqlite;
using QsoRipper.Domain;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Sqlite;

namespace QsoRipper.Engine.Storage.Sqlite.Tests;

public sealed class QrzDeletionTests
{
    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task LegacyQrzIdPreservesDeleteIntentWhenUploadWasNotSent(bool resolveManually)
    {
        using var storage = new SqliteStorageBuilder().InMemory().Build();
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
        using var storage = new SqliteStorageBuilder().InMemory().Build();
        var identity = await storage.GetLogbookIdentityAsync();
        await storage.InsertLogQsoOnceAsync(identity, "operation", [1], new QsoRecord { LocalId = "id" }, 2, 1);
        Assert.True((await storage.SoftDeleteQsoWithRemoteIntentAsync("id", DateTimeOffset.UtcNow, true))!.PendingRemoteDelete);
        await storage.SetLogQsoOperationSyncAsync("operation", 4, 1, null);
        Assert.False((await storage.GetQsoAsync("id"))!.PendingRemoteDelete);
        Assert.Empty(await storage.ListUploadClaimsAsync());
    }

    [Fact]
    public async Task DuplicateRepairRollsBackKeeperWhenVictimDeleteFails()
    {
        var path = Path.Combine(Path.GetTempPath(), "qso-repair-test-" + Guid.NewGuid().ToString("N"), "log.db");
        using var storage = new SqliteStorageBuilder().Path(path).Build();
        var keeper = new QsoRecord { LocalId = "keeper", WorkedCallsign = "W1AAA", QrzLogid = "123" };
        var victim = new QsoRecord { LocalId = "victim", WorkedCallsign = "W1BBB", QrzLogid = "123" };
        await storage.InsertQsoAsync(keeper);
        await storage.InsertQsoAsync(victim);
        using var connection = new SqliteConnection($"Data Source={path}");
        await connection.OpenAsync();
        using var trigger = connection.CreateCommand();
        trigger.CommandText = "CREATE TRIGGER fail_test_delete BEFORE DELETE ON qsos WHEN OLD.local_id = 'victim' BEGIN SELECT RAISE(ABORT, 'test'); END";
        await trigger.ExecuteNonQueryAsync();
        var merged = keeper.Clone();
        merged.Comment = "merged value";
        await Assert.ThrowsAsync<SqliteException>(async () => await storage.RepairDuplicateQrzGroupAsync([keeper, victim], merged));
        Assert.False((await storage.GetQsoAsync("keeper"))!.HasComment);
        Assert.NotNull(await storage.GetQsoAsync("victim"));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task DeleteIntentSurvivesPendingUploadUntilItsOutcomeIsKnown(bool uploaded)
    {
        using var storage = new SqliteStorageBuilder().InMemory().Build();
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
    public async Task AttemptSurvivesRestartAndBlocksRestoreUntilRetryCompletes()
    {
        var path = Path.Combine(Path.GetTempPath(), "qso-delete-test-" + Guid.NewGuid().ToString("N"), "log.db");
        var qso = new QsoRecord { LocalId = "id", QrzLogid = "123", SyncStatus = SyncStatus.Synced };
        qso.ExtraFields["APP_QRZLOG_LOGID"] = "123";
        qso.ExtraFields["APP_QRZ_LOGID"] = "123";
        using (var first = new SqliteStorageBuilder().Path(path).Build())
        using (var second = new SqliteStorageBuilder().Path(path).Build())
        {
            await first.InsertQsoAsync(qso);
            await first.SoftDeleteQsoAsync("id", DateTimeOffset.UtcNow, true);
            using var guard = await first.TryAcquireUploadGuardAsync("id", CreateSyncProvider.Qrz);
            Assert.NotNull(guard);
            Assert.NotNull(await first.BeginQrzRemoteDeleteAsync("id", "123"));
            var busy = await Assert.ThrowsAsync<InvalidOperationException>(async () => await second.RestoreQsoAsync("id"));
            Assert.Contains("progress", busy.Message, StringComparison.OrdinalIgnoreCase);
            Assert.False(await second.UpdateQsoAsync(qso));
            await Assert.ThrowsAsync<InvalidOperationException>(async () => await second.DeleteQsoAsync("id"));
        }

        using var reopened = new SqliteStorageBuilder().Path(path).Build();
        var unknown = await Assert.ThrowsAsync<InvalidOperationException>(async () => await reopened.RestoreQsoAsync("id"));
        Assert.Contains("unknown", unknown.Message, StringComparison.OrdinalIgnoreCase);
        await Assert.ThrowsAsync<InvalidOperationException>(async () => await reopened.PurgeDeletedQsosAsync(["id"], null));
        using (var retry = await reopened.TryAcquireUploadGuardAsync("id", CreateSyncProvider.Qrz))
        {
            Assert.NotNull(retry);
            Assert.NotNull(await reopened.BeginQrzRemoteDeleteAsync("id", "123"));
            var finished = await reopened.CompleteQrzRemoteDeleteAsync("id", "123");
            Assert.NotNull(finished);
            Assert.False(finished.HasQrzLogid);
            Assert.False(finished.PendingRemoteDelete);
        }
        Assert.True(await reopened.RestoreQsoAsync("id"));
        var saved = (await reopened.GetQsoAsync("id"))!;
        Assert.Null(saved.DeletedAt);
        Assert.Equal(SyncStatus.LocalOnly, saved.SyncStatus);
        Assert.DoesNotContain("APP_QRZLOG_LOGID", saved.ExtraFields.Keys);
        Assert.DoesNotContain("APP_QRZ_LOGID", saved.ExtraFields.Keys);
    }

    [Fact]
    public async Task RestoredOrReplacedSnapshotCannotBeDeletedOrPurged()
    {
        using var storage = new SqliteStorageBuilder().InMemory().Build();
        var qso = new QsoRecord { LocalId = "id", QrzLogid = "123", SyncStatus = SyncStatus.Synced };
        await storage.InsertQsoAsync(qso);
        await storage.SoftDeleteQsoAsync("id", DateTimeOffset.UtcNow.AddMinutes(-2), true);
        var old = (await storage.GetQsoAsync("id"))!;
        Assert.True(await storage.RestoreQsoAsync("id"));
        using (var guard = await storage.TryAcquireUploadGuardAsync("id", CreateSyncProvider.Qrz))
        {
            Assert.Null(await storage.BeginQrzRemoteDeleteAsync("id", "123"));
        }
        await storage.SoftDeleteQsoAsync("id", DateTimeOffset.UtcNow, false);
        Assert.False(await storage.PurgeDeletedQsoIfUnchangedAsync(old));
        Assert.NotNull(await storage.GetQsoAsync("id"));
    }
}
