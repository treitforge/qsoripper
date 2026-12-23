using Google.Protobuf.WellKnownTypes;
using Microsoft.Data.Sqlite;
using QsoRipper.Domain;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Sqlite;

namespace QsoRipper.Engine.Storage.Sqlite.Tests;

public sealed class UploadClaimTests
{
    [Fact]
    public async Task QrzDownloadCannotMergeAcrossConnectionsWhileUploadNeedsReview()
    {
        var path = Path.Combine(Path.GetTempPath(), "qso-claim-merge-" + Guid.NewGuid().ToString("N"), "log.db");
        using var uploader = new SqliteStorageBuilder().Path(path).Build();
        using var downloader = new SqliteStorageBuilder().Path(path).Build();
        var identity = await uploader.GetLogbookIdentityAsync();
        var original = new QsoRecord { LocalId = "id", WorkedCallsign = "W1AW" };
        await uploader.InsertQsoAsync(original);
        using var guard = await uploader.TryAcquireUploadGuardAsync("id", CreateSyncProvider.Qrz);
        var claim = (await uploader.BeginUploadClaimAsync(original, CreateSyncProvider.Qrz, null))!;
        var remote = original.Clone();
        remote.QrzLogid = "123";
        remote.SyncStatus = SyncStatus.Synced;
        Assert.False(await downloader.UpdateQsoFromQrzIfUnchangedAsync(original, remote));
        Assert.False((await downloader.GetQsoAsync("id"))!.HasQrzLogid);
        await uploader.ResolveUploadClaimAsync(identity, claim, UploadClaimResolution.VerifiedNotUploadedAllowRetry, null);
        Assert.True(await downloader.UpdateQsoFromQrzIfUnchangedAsync(original, remote));
    }

    [Theory]
    [InlineData(" ")]
    [InlineData("\t")]
    public async Task WhitespaceOnlyQrzIdCannotBeginUpload(string logid)
    {
        using var storage = new SqliteStorageBuilder().InMemory().Build();
        var target = new QsoRecord { LocalId = "target", QrzLogid = logid, SyncStatus = SyncStatus.Modified };
        await storage.InsertQsoAsync(target);
        using var guard = await storage.TryAcquireUploadGuardAsync(target.LocalId, CreateSyncProvider.Qrz);
        await Assert.ThrowsAsync<InvalidOperationException>(async () =>
            await storage.BeginUploadClaimAsync(target, CreateSyncProvider.Qrz, null));
        Assert.Empty(await storage.ListUploadClaimsAsync());
    }

    [Fact]
    public async Task KnownQrzIdLinkedToAnotherQsoCannotBeginUpload()
    {
        using var storage = new SqliteStorageBuilder().InMemory().Build();
        var other = new QsoRecord { LocalId = "other", QrzLogid = "remote-1" };
        var target = new QsoRecord { LocalId = "target", QrzLogid = "remote-1", SyncStatus = SyncStatus.Modified };
        await storage.InsertQsoAsync(other);
        await storage.InsertQsoAsync(target);
        using var guard = await storage.TryAcquireUploadGuardAsync(target.LocalId, CreateSyncProvider.Qrz);
        await Assert.ThrowsAsync<InvalidOperationException>(async () =>
            await storage.BeginUploadClaimAsync(target, CreateSyncProvider.Qrz, null));
        Assert.Empty(await storage.ListUploadClaimsAsync());
    }

    [Fact]
    public async Task LegacyCandidateIndexTracksRecordChangesAndIsUsedByTheQuery()
    {
        var path = Path.Combine(Path.GetTempPath(), "qso-index-" + Guid.NewGuid().ToString("N"), "log.db");
        using (var storage = new SqliteStorageBuilder().Path(path).Build())
        {
            var other = new QsoRecord { LocalId = "other" };
            await storage.InsertQsoAsync(other);
            other.ExtraFields["APP_QRZLOG_LOGID"] = "12345";
            await storage.UpdateQsoAsync(other);
            var target = new QsoRecord { LocalId = "target" };
            await storage.InsertQsoAsync(target);
            using var guard = await storage.TryAcquireUploadGuardAsync(target.LocalId, CreateSyncProvider.Qrz);
            var claim = (await storage.BeginUploadClaimAsync(target, CreateSyncProvider.Qrz, null))!;
            await Assert.ThrowsAsync<InvalidOperationException>(async () => await storage.CompleteUploadClaimAsync(claim, "12345"));
            other.ExtraFields.Clear();
            await storage.UpdateQsoAsync(other);
            await storage.CompleteUploadClaimAsync(claim, "12345");
            await storage.DeleteQsoAsync(other.LocalId);
        }
        using var reopened = new SqliteStorageBuilder().Path(path).Build();
        using var connection = new SqliteConnection($"Data Source={path}");
        await connection.OpenAsync();
        using var command = connection.CreateCommand();
        command.CommandText = """
            EXPLAIN QUERY PLAN SELECT record FROM qsos INDEXED BY idx_qsos_legacy_qrz_candidates WHERE local_id != $local_id AND
                (instr(record,X'4150505F51525A4C4F475F4C4F474944')>0 OR instr(record,X'4150505F51525A5F4C4F474944')>0)
            """;
        command.Parameters.AddWithValue("$local_id", "target");
        using var reader = await command.ExecuteReaderAsync();
        var plans = new List<string>();
        while (await reader.ReadAsync())
        {
            plans.Add(reader.GetString(3));
        }
        Assert.Contains(plans, plan => plan.Contains("idx_qsos_legacy_qrz_candidates", StringComparison.Ordinal));
        Assert.Equal("12345", (await reopened.GetQsoAsync("target"))!.QrzLogid);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task MetadataPatchPreservesRemoteDeleteIntent(bool deleteRemote)
    {
        using var storage = new SqliteStorageBuilder().InMemory().Build();
        var qso = new QsoRecord { LocalId = "id", WorkedCallsign = "W1AW" };
        await storage.InsertQsoAsync(qso);
        await storage.SoftDeleteQsoAsync("id", DateTimeOffset.UtcNow, deleteRemote);
        await storage.UpdateQrzSyncMetadataAsync("id", qso.UpdatedAt, "12345");
        Assert.Equal(deleteRemote, (await storage.GetQsoAsync("id"))!.PendingRemoteDelete);
    }

    [Fact]
    public async Task RepeatedDeletePreservesQueuedRemoteDeletionAndOriginalTime()
    {
        using var storage = new SqliteStorageBuilder().InMemory().Build();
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
    public async Task DuplicateQrzIdKeepsBothQsosAndClaimAfterRestart(bool manual, bool deleted, bool legacy)
    {
        var path = Path.Combine(Path.GetTempPath(), "qso-claims-" + Guid.NewGuid().ToString("N"), "log.db");
        string identity;
        string revision;
        using (var storage = new SqliteStorageBuilder().Path(path).Build())
        {
            identity = await storage.GetLogbookIdentityAsync();
            var other = new QsoRecord { LocalId = "other", WorkedCallsign = "W1AAA" };
            if (legacy)
            {
                other.ExtraFields["APP_QRZ_LOGID"] = " 12345 ";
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
            revision = claim.Revision;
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
        }
        using var reopened = new SqliteStorageBuilder().Path(path).Build();
        Assert.Equal("W1AAA", (await reopened.GetQsoAsync("other"))!.WorkedCallsign);
        Assert.False((await reopened.GetQsoAsync("target"))!.HasQrzLogid);
        var savedClaim = Assert.Single(await reopened.ListUploadClaimsAsync());
        Assert.Equal(revision, savedClaim.Revision);
        using var retryGuard = await reopened.TryAcquireUploadGuardAsync("target", CreateSyncProvider.Qrz);
        await reopened.ResolveUploadClaimAsync(identity, savedClaim, UploadClaimResolution.AlreadyUploaded, "54321");
        Assert.Equal("54321", (await reopened.GetQsoAsync("target"))!.QrzLogid);
    }

    [Fact]
    public async Task AliasConnectionsShareGuardWithoutBlockingLocalWrites()
    {
        var directory = Path.Combine(Path.GetTempPath(), "qso-claims-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(directory);
        var alias = directory + "-link";
        if (OperatingSystem.IsWindows())
        {
            return; // Windows symlinks require a runtime-specific privilege.
        }
        Directory.CreateSymbolicLink(alias, directory);
        var path = Path.Combine(directory, "log.db");
        using var first = new SqliteStorageBuilder().Path(path).Build();
        using var second = new SqliteStorageBuilder().Path(Path.Combine(alias, "log.db")).Build();
        Assert.Equal(await first.GetLogbookIdentityAsync(), await second.GetLogbookIdentityAsync());
        Assert.Equal(0x3e, UploadGuardStripe.Get("00000000-0000-0000-0000-000000000001", CreateSyncProvider.Qrz, "K7AA"));
        using (var guard = await first.TryAcquireUploadGuardAsync("qso", CreateSyncProvider.Qrz))
        {
            Assert.NotNull(guard);
            using var other = await second.TryAcquireUploadGuardAsync("qso", CreateSyncProvider.Qrz);
            Assert.Null(other);
            await second.InsertQsoAsync(new QsoRecord { LocalId = "unrelated" });
            Assert.NotNull(await first.GetQsoAsync("unrelated"));
        }
        using var released = await second.TryAcquireUploadGuardAsync("qso", CreateSyncProvider.Qrz);
        Assert.NotNull(released);
    }

    [Theory]
    [InlineData(CreateSyncProvider.Qrz)]
    [InlineData(CreateSyncProvider.Lotw)]
    public async Task StaleCandidateCannotClaimAlreadyUploadedQso(CreateSyncProvider provider)
    {
        using var storage = new SqliteStorageBuilder().InMemory().Build();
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
    public async Task ReconciliationPreservesLaterEditAndPurgeRequiresResolution()
    {
        var path = Path.Combine(Path.GetTempPath(), "qso-claims-" + Guid.NewGuid().ToString("N"), "log.db");
        using var storage = new SqliteStorageBuilder().Path(path).Build();
        var identity = await storage.GetLogbookIdentityAsync();
        var timestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow);
        var qso = new QsoRecord { LocalId = "id", WorkedCallsign = "W1AW", UpdatedAt = timestamp };
        await storage.InsertQsoAsync(qso);
        UploadClaim claim;
        using (await storage.TryAcquireUploadGuardAsync(qso.LocalId, CreateSyncProvider.Qrz))
        {
            claim = (await storage.BeginUploadClaimAsync(qso, CreateSyncProvider.Qrz, null))!;
        }
        var edited = qso.Clone();
        edited.Comment = "A later edit at the same timestamp";
        edited.LotwSyncStatus = LotwSyncStatus.Uploaded;
        await storage.UpdateQsoAsync(edited);
        await storage.SoftDeleteQsoAsync("id", DateTimeOffset.UtcNow, false);
        await Assert.ThrowsAsync<InvalidOperationException>(async () => await storage.PurgeDeletedQsosAsync(["id"], null));
        using (await storage.TryAcquireUploadGuardAsync(qso.LocalId, CreateSyncProvider.Qrz))
        {
            await storage.ResolveUploadClaimAsync(identity, claim, UploadClaimResolution.AlreadyUploaded, "1234");
        }
        var saved = (await storage.GetQsoAsync("id"))!;
        Assert.Equal(edited.Comment, saved.Comment);
        Assert.Equal(SyncStatus.Modified, saved.SyncStatus);
        Assert.False(saved.PendingRemoteDelete);
        Assert.Equal(1, await storage.PurgeDeletedQsosAsync(["id"], null));
        using var connection = new SqliteConnection($"Data Source={path}");
        await connection.OpenAsync();
        using var command = connection.CreateCommand();
        command.CommandText = "SELECT qrz_logid FROM qso_upload_reconciliations WHERE revision = $revision";
        command.Parameters.AddWithValue("$revision", claim.Revision);
        Assert.Equal(DBNull.Value, await command.ExecuteScalarAsync());
    }

    [Fact]
    public async Task OtherProviderMetadataDoesNotMakeUploadModified()
    {
        using var storage = new SqliteStorageBuilder().InMemory().Build();
        var qso = new QsoRecord { LocalId = "id", WorkedCallsign = "W1AW" };
        await storage.InsertQsoAsync(qso);
        using var guard = await storage.TryAcquireUploadGuardAsync("id", CreateSyncProvider.Lotw);
        var claim = (await storage.BeginUploadClaimAsync(qso, CreateSyncProvider.Lotw, null))!;
        var changed = qso.Clone();
        changed.QrzLogid = "123";
        changed.SyncStatus = SyncStatus.Synced;
        await storage.UpdateQsoAsync(changed);
        await storage.CompleteUploadClaimAsync(claim, null);
        Assert.Equal(LotwSyncStatus.Uploaded, (await storage.GetQsoAsync("id"))!.LotwSyncStatus);
    }
}
