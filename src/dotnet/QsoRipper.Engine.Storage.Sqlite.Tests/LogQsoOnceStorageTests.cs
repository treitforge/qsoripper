using Microsoft.Data.Sqlite;
using QsoRipper.Domain;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Sqlite;

namespace QsoRipper.Engine.Storage.Sqlite.Tests;

public sealed class LogQsoOnceStorageTests
{
    [Fact]
    public async Task UnresolvedSyncSurvivesReopenAndIsScopedToProvider()
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-once-" + Guid.NewGuid().ToString("N"), "log.db");
        using (var storage = new SqliteStorageBuilder().Path(path).Build())
        {
            var identity = await storage.GetLogbookIdentityAsync();
            await storage.InsertLogQsoOnceAsync(identity, "op", [1], new QsoRecord { LocalId = "id" }, 2, 5);
        }
        using var reopened = new SqliteStorageBuilder().Path(path).Build();
        Assert.True(await reopened.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Qrz));
        Assert.True(await reopened.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Lotw));
        Assert.False(await reopened.HasUnresolvedCreateSyncAsync("other", CreateSyncProvider.Qrz));
        var qrzClaim = (await reopened.ListUploadClaimsAsync()).Single(claim => claim.Provider == CreateSyncProvider.Qrz);
        await reopened.CompleteUploadClaimAsync(qrzClaim, "remote");
        var lotwClaim = Assert.Single(await reopened.ListUploadClaimsAsync());
        await reopened.ResolveUploadClaimAsync(await reopened.GetLogbookIdentityAsync(), lotwClaim, UploadClaimResolution.VerifiedNotUploadedAllowRetry, null);
        Assert.False(await reopened.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Qrz));
        Assert.False(await reopened.HasUnresolvedCreateSyncAsync("id", CreateSyncProvider.Lotw));
    }
    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task RejectionAndCreateShareOneAtomicDecisionAcrossConnections(bool rejectionWins)
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-once-" + Guid.NewGuid().ToString("N"), "log.db");
        using var first = new SqliteStorageBuilder().Path(path).Build();
        using var second = new SqliteStorageBuilder().Path(path).Build();
        var identity = await first.GetLogbookIdentityAsync();
        var qso = new QsoRecord { LocalId = "qso-1", WorkedCallsign = "K1ABC" };
        var rejectionReady = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var createReady = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var allowRejection = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var allowCreate = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var rejectionTask = Task.Run(async () =>
        {
            Assert.Null(await first.GetLogQsoOperationAsync("operation"));
            rejectionReady.SetResult();
            await allowRejection.Task;
            return await first.RejectLogQsoOnceAsync(identity, "operation", [1, 2]);
        });
        var createTask = Task.Run(async () =>
        {
            Assert.Null(await second.GetLogQsoOperationAsync("operation"));
            createReady.SetResult();
            await allowCreate.Task;
            return await second.InsertLogQsoOnceAsync(identity, "operation", [1, 2], qso, 1, 1);
        });
        await Task.WhenAll(rejectionReady.Task, createReady.Task);
        if (rejectionWins)
        {
            allowRejection.SetResult();
            await rejectionTask;
            allowCreate.SetResult();
        }
        else
        {
            allowCreate.SetResult();
            await createTask;
            allowRejection.SetResult();
        }
        var rejected = await rejectionTask;
        var inserted = await createTask;
        Assert.Equal(rejected.LocalId, inserted.Operation.LocalId);
        Assert.Equal(!rejectionWins, inserted.Inserted);
        Assert.Equal(rejectionWins ? "" : "qso-1", rejected.LocalId);
        Assert.Equal(rejectionWins ? 0 : 1, (await first.ListQsosAsync(new QsoListQuery())).Count);
        await Assert.ThrowsAsync<LogQsoOperationMismatchException>(async () =>
            await first.RejectLogQsoOnceAsync(identity, "operation", [9]));
        await Assert.ThrowsAsync<LogbookIdentityMismatchException>(async () =>
            await first.RejectLogQsoOnceAsync("other", "operation", [1, 2]));
        using var reopened = new SqliteStorageBuilder().Path(path).Build();
        Assert.Equal(rejected.LocalId, (await reopened.GetLogQsoOperationAsync("operation"))!.LocalId);
    }

    [Fact]
    public async Task IdentityJournalAndPurgeSurviveReopen()
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-once-" + Guid.NewGuid().ToString("N"), "log.db");
        string identity;
        using (var storage = new SqliteStorageBuilder().Path(path).Build())
        {
            identity = await storage.GetLogbookIdentityAsync();
            var result = await storage.InsertLogQsoOnceAsync(identity, "op-1", [1, 2],
                new QsoRecord { LocalId = "qso-1", WorkedCallsign = "K1ABC" }, 2, 1);
            Assert.True(result.Inserted);
            var claim = Assert.Single(await storage.ListUploadClaimsAsync());
            await storage.CompleteUploadClaimAsync(claim, "remote");
            await storage.SoftDeleteQsoAsync("qso-1", DateTimeOffset.UtcNow, false);
            await storage.PurgeDeletedQsosAsync(["qso-1"], null);
        }
        using (var legacy = new SqliteConnection($"Data Source={path}"))
        {
            await legacy.OpenAsync();
            using var command = legacy.CreateCommand();
            command.CommandText = "UPDATE qso_create_operations SET qrz_logid = 'legacy-remote' WHERE operation_id = 'op-1'";
            await command.ExecuteNonQueryAsync();
        }
        using var reopened = new SqliteStorageBuilder().Path(path).Build();
        Assert.Equal(identity, await reopened.GetLogbookIdentityAsync());
        var replay = await reopened.InsertLogQsoOnceAsync(identity, "op-1", [1, 2],
            new QsoRecord { LocalId = "qso-2" }, 2, 1);
        Assert.False(replay.Inserted);
        Assert.Equal("qso-1", replay.Operation.LocalId);
        Assert.Null(replay.Operation.Qso);
        Assert.Null(replay.Operation.QrzLogid);
        await Assert.ThrowsAsync<LogQsoOperationMismatchException>(async () =>
            await reopened.InsertLogQsoOnceAsync(identity, "op-1", [9], new QsoRecord { LocalId = "qso-2" }, 2, 1));
        await Assert.ThrowsAsync<LogbookIdentityMismatchException>(async () =>
            await reopened.InsertLogQsoOnceAsync("other", "op-2", [1], new QsoRecord { LocalId = "qso-2" }, 2, 1));
    }

    [Fact]
    public async Task SeparateConnectionsSerializeDuplicateOperations()
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-once-" + Guid.NewGuid().ToString("N"), "log.db");
        using var first = new SqliteStorageBuilder().Path(path).Build();
        using var second = new SqliteStorageBuilder().Path(path).Build();
        var identity = await first.GetLogbookIdentityAsync();
        var tasks = new[] { first, second }.Select((store, index) => Task.Run(async () =>
            await store.InsertLogQsoOnceAsync(identity, "op-1", [1],
                new QsoRecord { LocalId = "qso-" + index, WorkedCallsign = "K1ABC" }, 1, 1)));
        var results = await Task.WhenAll(tasks);
        Assert.Single(results, result => result.Inserted);
        Assert.Equal(results[0].Operation.LocalId, results[1].Operation.LocalId);
        Assert.Single(await first.ListQsosAsync(new QsoListQuery()));
    }

    [Fact]
    public async Task FailedQsoInsertDoesNotCreateJournalEntry()
    {
        using var storage = new SqliteStorageBuilder().InMemory().Build();
        var identity = await storage.GetLogbookIdentityAsync();
        await storage.InsertQsoAsync(new QsoRecord { LocalId = "existing", WorkedCallsign = "K1ABC" });

        await Assert.ThrowsAsync<SqliteException>(async () =>
            await storage.InsertLogQsoOnceAsync(identity, "operation", [1],
                new QsoRecord { LocalId = "existing", WorkedCallsign = "K2ABC" }, 1, 1));
        Assert.Null(await storage.GetLogQsoOperationAsync("operation"));
        Assert.Equal("K1ABC", (await storage.GetQsoAsync("existing"))!.WorkedCallsign);
    }

    [Fact]
    public async Task EmptyLocalIdIsReservedForRejections()
    {
        using var storage = new SqliteStorageBuilder().InMemory().Build();
        var identity = await storage.GetLogbookIdentityAsync();
        await Assert.ThrowsAsync<ArgumentException>(async () =>
            await storage.InsertLogQsoOnceAsync(identity, "operation", [1], new QsoRecord(), 1, 1));
        Assert.Null(await storage.GetLogQsoOperationAsync("operation"));
        Assert.Empty(await storage.ListQsosAsync(new QsoListQuery()));
    }
}
