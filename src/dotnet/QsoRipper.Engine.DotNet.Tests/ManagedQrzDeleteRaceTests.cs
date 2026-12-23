using System.Reflection;
using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Engine.QrzLogbook;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;
using QsoRipper.Engine.Storage.Sqlite;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class ManagedQrzDeleteRaceTests
{
    [Fact]
    public async Task UnknownRemoteDeletionReturnsActionableFailedPrecondition()
    {
        var storage = new MemoryStorage();
        var qso = new QsoRecord { LocalId = "id", QrzLogid = "123", SyncStatus = SyncStatus.Synced };
        await storage.InsertQsoAsync(qso);
        await storage.SoftDeleteQsoAsync("id", DateTimeOffset.UtcNow, true);
        using (var guard = await storage.TryAcquireUploadGuardAsync("id", CreateSyncProvider.Qrz))
        {
            Assert.NotNull(await storage.BeginQrzRemoteDeleteAsync("id", "123"));
        }
        var state = new ManagedEngineState(
            Path.Combine(Path.GetTempPath(), "qso-delete-status-" + Guid.NewGuid().ToString("N"), "config.toml"), storage);
        var service = new ManagedLogbookGrpcService(state);
        var restore = await Assert.ThrowsAsync<RpcException>(() => service.RestoreQso(new RestoreQsoRequest { LocalId = "id" }, null!));
        Assert.Equal(StatusCode.FailedPrecondition, restore.StatusCode);
        Assert.Contains("Retry QRZ sync", restore.Status.Detail, StringComparison.Ordinal);
        var delete = await Assert.ThrowsAsync<RpcException>(() => service.DeleteQso(new DeleteQsoRequest { LocalId = "id" }, null!));
        Assert.Equal(StatusCode.FailedPrecondition, delete.StatusCode);
    }

    [Fact]
    public async Task DeleteIntentUsesQrzIdLinkedImmediatelyBeforeStoreMutation()
    {
        var underlying = new MemoryStorage();
        var logbook = DispatchProxy.Create<ILogbookStore, LinkBeforeDeleteProxy>();
        ((LinkBeforeDeleteProxy)logbook).Inner = underlying.Logbook;
        var state = new ManagedEngineState(
            Path.Combine(Path.GetTempPath(), "qso-delete-intent-" + Guid.NewGuid().ToString("N"), "config.toml"),
            new TestStorage(underlying, logbook));
        state.SetSessionStationProfileOverride(new StationProfile { ProfileName = "Test", StationCallsign = "K7TST" });
        var logged = state.LogQso(new LogQsoRequest
        {
            Qso = new QsoRecord
            {
                WorkedCallsign = "W1AW",
                Band = Band._20M,
                Mode = Mode.Cw,
                UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            },
        });

        var outcome = state.DeleteQso(logged.LocalId, queueRemoteDelete: true);

        Assert.True(outcome.RemoteDeleteQueued);
        Assert.False(outcome.MissingQrzLogid);
        var saved = (await underlying.GetQsoAsync(logged.LocalId))!;
        Assert.Equal("LINKED-1", saved.QrzLogid);
        Assert.True(saved.PendingRemoteDelete);
    }

    [Fact]
    public async Task PurgeDoesNotRemoveQsoRestoredAfterRemoteDelete()
    {
        var underlying = new MemoryStorage();
        var logbook = DispatchProxy.Create<ILogbookStore, RestoreBeforePurgeProxy>();
        ((RestoreBeforePurgeProxy)logbook).Inner = underlying.Logbook;
        var api = new FakeQrzApi();
        var state = new ManagedEngineState(
            Path.Combine(Path.GetTempPath(), "qso-purge-race-" + Guid.NewGuid().ToString("N"), "config.toml"),
            new TestStorage(underlying, logbook), null, null, null, null, new QrzSyncEngine(api), null, null);
        state.SaveSetup(new SaveSetupRequest
        {
            QrzLogbookApiKey = "test-only-key",
            StationProfile = new StationProfile { ProfileName = "Test", StationCallsign = "K7TST" },
        });
        var logged = state.LogQso(new LogQsoRequest
        {
            SyncToQrz = true,
            Qso = new QsoRecord
            {
                WorkedCallsign = "W1AW",
                Band = Band._20M,
                Mode = Mode.Cw,
                UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            },
        });
        Assert.True(state.DeleteQso(logged.LocalId, queueRemoteDelete: true).RemoteDeleteQueued);

        var outcome = state.PurgeDeletedQsos([logged.LocalId], null, includePendingRemoteDeletes: true);

        Assert.Equal(1, api.DeleteCount);
        Assert.Equal(1, outcome.RemoteDeletesPushed);
        Assert.Equal(0, outcome.PurgedCount);
        var saved = (await underlying.GetQsoAsync(logged.LocalId))!;
        Assert.Null(saved.DeletedAt);
        Assert.False(saved.HasQrzLogid);
        Assert.Equal(SyncStatus.LocalOnly, saved.SyncStatus);
    }

    [Fact]
    public async Task ConfirmedDeletionDoesNotRestoreLegacyQrzIdAtStartup()
    {
        var directory = Path.Combine(Path.GetTempPath(), "qso-deleted-id-" + Guid.NewGuid().ToString("N"));
        var database = Path.Combine(directory, "log.db");
        using (var storage = new SqliteStorageBuilder().Path(database).Build())
        {
            var qso = new QsoRecord { LocalId = "id", QrzLogid = "123", SyncStatus = SyncStatus.Synced };
            qso.ExtraFields["APP_QRZLOG_LOGID"] = "123";
            qso.ExtraFields["APP_QRZ_LOGID"] = "123";
            await storage.InsertQsoAsync(qso);
            await storage.SoftDeleteQsoAsync("id", DateTimeOffset.UtcNow, true);
            using var guard = await storage.TryAcquireUploadGuardAsync("id", CreateSyncProvider.Qrz);
            Assert.NotNull(await storage.BeginQrzRemoteDeleteAsync("id", "123"));
            Assert.NotNull(await storage.CompleteQrzRemoteDeleteAsync("id", "123"));
        }
        using var reopened = new SqliteStorageBuilder().Path(database).Build();
        _ = new ManagedEngineState(Path.Combine(directory, "config.toml"), reopened);
        var deleted = (await reopened.GetQsoAsync("id"))!;
        Assert.False(deleted.HasQrzLogid);
        Assert.DoesNotContain("APP_QRZLOG_LOGID", deleted.ExtraFields.Keys);
        Assert.DoesNotContain("APP_QRZ_LOGID", deleted.ExtraFields.Keys);
        Assert.True(await reopened.RestoreQsoAsync("id"));
        Assert.Equal(SyncStatus.LocalOnly, (await reopened.GetQsoAsync("id"))!.SyncStatus);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task StartupRepairKeepsEntireDuplicateGroupWithUnresolvedActivity(bool deletionAttempt)
    {
        var storage = new MemoryStorage();
        var victim = new QsoRecord { LocalId = "victim", WorkedCallsign = "W1AAA" };
        if (deletionAttempt)
        {
            victim.QrzLogid = "123";
        }
        await storage.InsertQsoAsync(victim);
        using (var guard = await storage.TryAcquireUploadGuardAsync(victim.LocalId, CreateSyncProvider.Qrz))
        {
            if (deletionAttempt)
            {
                await storage.SoftDeleteQsoAsync(victim.LocalId, DateTimeOffset.UtcNow, true);
                Assert.NotNull(await storage.BeginQrzRemoteDeleteAsync(victim.LocalId, "123"));
            }
            else
            {
                Assert.NotNull(await storage.BeginUploadClaimAsync(victim, CreateSyncProvider.Qrz, null));
                victim.QrzLogid = "123";
                Assert.True(await storage.UpdateQsoAsync(victim));
            }
        }
        await storage.InsertQsoAsync(new QsoRecord { LocalId = "keeper", WorkedCallsign = "W1BBB", QrzLogid = "123" });
        _ = new ManagedEngineState(Path.Combine(Path.GetTempPath(), "qso-repair-" + Guid.NewGuid().ToString("N"), "config.toml"), storage);
        Assert.NotNull(await storage.GetQsoAsync("keeper"));
        Assert.NotNull(await storage.GetQsoAsync("victim"));
    }

    [Fact]
    public async Task CreateDuplicateReportsSanitizedReviewErrorWithoutRepeatingUpload()
    {
        var storage = new MemoryStorage();
        var api = new FakeQrzApi { Duplicate = true };
        var state = new ManagedEngineState(
            Path.Combine(Path.GetTempPath(), "qso-duplicate-" + Guid.NewGuid().ToString("N"), "config.toml"),
            storage, null, null, null, null, new QrzSyncEngine(api), null, null);
        state.SaveSetup(new SaveSetupRequest
        {
            QrzLogbookApiKey = "test-only-key",
            StationProfile = new StationProfile { ProfileName = "Test", StationCallsign = "K7TST" },
        });
        var request = new LogQsoOnceRequest
        {
            OperationId = Guid.NewGuid().ToString("D"),
            ExpectedLogbookId = state.GetLogbookIdentity().LogbookId,
            Qso = new QsoRecord
            {
                WorkedCallsign = "W1AW",
                Band = Band._20M,
                Mode = Mode.Cw,
                UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            },
            SyncToQrz = true,
        };
        var first = state.LogQsoOnce(request);
        Assert.Equal(LogQsoOnceSyncState.Unknown, first.QrzSyncState);
        Assert.Equal(QrzSyncEngine.DuplicateReviewMessage, first.QrzSyncError);
        Assert.Equal(1, api.UploadCount);
        Assert.Single(await storage.ListUploadClaimsAsync());
        var replay = state.LogQsoOnce(request.Clone());
        Assert.Equal(first.LocalId, replay.LocalId);
        Assert.Equal(LogQsoOnceSyncState.Unknown, replay.QrzSyncState);
        Assert.Equal(1, api.UploadCount);
    }

    [Fact]
    public async Task RejectedDuplicateQrzIdSurvivesEngineStartupRepair()
    {
        var directory = Path.Combine(Path.GetTempPath(), "qso-qrz-collision-" + Guid.NewGuid().ToString("N"));
        var database = Path.Combine(directory, "log.db");
        string identity;
        using (var storage = new SqliteStorageBuilder().Path(database).Build())
        {
            identity = await storage.GetLogbookIdentityAsync();
            var other = new QsoRecord { LocalId = "other", WorkedCallsign = "W1AAA" };
            other.ExtraFields["APP_QRZLOG_LOGID"] = "12345";
            await storage.InsertQsoAsync(other);
            var target = new QsoRecord { LocalId = "target", WorkedCallsign = "W1BBB" };
            await storage.InsertQsoAsync(target);
            using var guard = await storage.TryAcquireUploadGuardAsync(target.LocalId, CreateSyncProvider.Qrz);
            var claim = (await storage.BeginUploadClaimAsync(target, CreateSyncProvider.Qrz, null))!;
            await Assert.ThrowsAsync<InvalidOperationException>(async () =>
                await storage.ResolveUploadClaimAsync(identity, claim, UploadClaimResolution.AlreadyUploaded, "12345"));
        }

        using var reopened = new SqliteStorageBuilder().Path(database).Build();
        _ = new ManagedEngineState(Path.Combine(directory, "config.toml"), reopened);
        Assert.Equal("W1AAA", (await reopened.GetQsoAsync("other"))!.WorkedCallsign);
        Assert.Equal("W1BBB", (await reopened.GetQsoAsync("target"))!.WorkedCallsign);
        Assert.Single(await reopened.ListUploadClaimsAsync());
    }

    [Theory]
    [InlineData("create")]
    [InlineData("update")]
    [InlineData("merge")]
    public async Task UploadCompletionDoesNotQueueRemoteDeletionAfterLocalDelete(string operation)
    {
        var underlying = new MemoryStorage();
        var logbook = DispatchProxy.Create<ILogbookStore, DeleteAfterUploadProxy>();
        ((DeleteAfterUploadProxy)logbook).Inner = underlying.Logbook;
        var state = new ManagedEngineState(
            Path.Combine(Path.GetTempPath(), "qso-delete-race-" + Guid.NewGuid().ToString("N"), "config.toml"),
            new TestStorage(underlying, logbook), null, null, null, null, new QrzSyncEngine(new FakeQrzApi()), null, null);
        state.SaveSetup(new SaveSetupRequest
        {
            QrzLogbookApiKey = "test-only-key",
            StationProfile = new StationProfile { ProfileName = "Test", StationCallsign = "K7TST" },
        });
        var initial = new QsoRecord
        {
            WorkedCallsign = "W1AW",
            Band = Band._20M,
            Mode = Mode.Cw,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
        };
        string id;
        if (operation == "create")
        {
            var created = state.LogQso(new LogQsoRequest { Qso = initial, SyncToQrz = true });
            Assert.True(created.SyncSuccess);
            id = created.LocalId;
        }
        else
        {
            id = state.LogQso(new LogQsoRequest { Qso = initial }).LocalId;
            var original = state.GetQso(id)!;
            var edited = original.Clone();
            edited.Comment = "A local edit";
            if (operation == "update")
            {
                Assert.True(state.UpdateQso(new UpdateQsoRequest { Qso = edited, SyncToQrz = true }).SyncSuccess);
            }
            else
            {
                Assert.True(state.MergeQsoUpdate(new MergeQsoUpdateRequest
                {
                    BaseQso = original,
                    Qso = edited,
                    SyncToQrz = true,
                }).SyncSuccess);
            }
        }
        var saved = await underlying.GetQsoAsync(id);
        Assert.NotNull(saved);
        Assert.NotNull(saved.DeletedAt);
        Assert.False(saved.PendingRemoteDelete);
        Assert.Equal("REMOTE-1", saved.QrzLogid);
    }

    private sealed class TestStorage(MemoryStorage inner, ILogbookStore logbook) : IEngineStorage
    {
        public ILogbookStore Logbook => logbook;
        public ILookupSnapshotStore LookupSnapshots => inner.LookupSnapshots;
        public string BackendName => inner.BackendName;
    }

    private sealed class FakeQrzApi : IQrzLogbookApi
    {
        public bool Duplicate { get; init; }
        public int UploadCount { get; private set; }
        public int DeleteCount { get; private set; }
        public Task<List<QsoRecord>> FetchQsosAsync(string? sinceDateYmd) => Task.FromResult(new List<QsoRecord>());
        public Task<string> UploadQsoAsync(QsoRecord qso, string? bookOwner = null)
        {
            UploadCount++;
            return Duplicate
                ? Task.FromException<string>(new QrzLogbookException("duplicate; provider-secret-must-not-appear"))
                : Task.FromResult("REMOTE-1");
        }
        public Task<string> UploadQsoWithReplaceAsync(QsoRecord qso, string? bookOwner = null) => Task.FromResult("REMOTE-1");
        public Task<string> UpdateQsoAsync(QsoRecord qso, string? bookOwner = null) => Task.FromResult("REMOTE-1");
        public Task<QrzLogbookStatus> GetStatusAsync() => Task.FromResult(new QrzLogbookStatus("K7TST", 0));
        public Task DeleteQsoAsync(string logid)
        {
            DeleteCount++;
            return Task.CompletedTask;
        }
    }
}

public class RestoreBeforePurgeProxy : DispatchProxy
{
    public required ILogbookStore Inner { get; set; }

    [System.Diagnostics.CodeAnalysis.SuppressMessage("Reliability", "CA2012:Use ValueTasks correctly", Justification = "The proxy returns the result to the caller.")]
    protected override object? Invoke(MethodInfo? targetMethod, object?[]? args)
    {
        ArgumentNullException.ThrowIfNull(targetMethod);
        if (targetMethod.Name != nameof(ILogbookStore.PurgeDeletedQsoIfUnchangedAsync))
        {
            return targetMethod.Invoke(Inner, args);
        }
        ArgumentNullException.ThrowIfNull(args);
        var expected = (QsoRecord)args[0]!;
        Inner.RestoreQsoAsync(expected.LocalId).GetAwaiter().GetResult();
        return targetMethod.Invoke(Inner, args);
    }
}

public class LinkBeforeDeleteProxy : DispatchProxy
{
    public required ILogbookStore Inner { get; set; }

    [System.Diagnostics.CodeAnalysis.SuppressMessage("Reliability", "CA2012:Use ValueTasks correctly", Justification = "The proxy returns the result to the caller.")]
    protected override object? Invoke(MethodInfo? targetMethod, object?[]? args)
    {
        ArgumentNullException.ThrowIfNull(targetMethod);
        if (targetMethod.Name == nameof(ILogbookStore.SoftDeleteQsoWithRemoteIntentAsync))
        {
            ArgumentNullException.ThrowIfNull(args);
            var current = Inner.GetQsoAsync((string)args[0]!).GetAwaiter().GetResult()!;
            current.QrzLogid = "LINKED-1";
            Inner.UpdateQsoAsync(current).GetAwaiter().GetResult();
        }
        return targetMethod.Invoke(Inner, args);
    }
}

public class DeleteAfterUploadProxy : DispatchProxy
{
    public required ILogbookStore Inner { get; set; }

    [System.Diagnostics.CodeAnalysis.SuppressMessage("Reliability", "CA2012:Use ValueTasks correctly", Justification = "The proxy returns the result to the caller.")]
    protected override object? Invoke(MethodInfo? targetMethod, object?[]? args)
    {
        ArgumentNullException.ThrowIfNull(targetMethod);
        if (targetMethod.Name != nameof(ILogbookStore.CompleteUploadClaimAsync))
        {
            return targetMethod.Invoke(Inner, args);
        }
        ArgumentNullException.ThrowIfNull(args);
        var claim = (UploadClaim)args[0]!;
        Inner.CompleteUploadClaimAsync(claim, (string?)args[1]).GetAwaiter().GetResult();
        Inner.SoftDeleteQsoAsync(claim.LocalId, DateTimeOffset.UtcNow, false).GetAwaiter().GetResult();
        return ValueTask.CompletedTask;
    }
}
