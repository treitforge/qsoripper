using Google.Protobuf.WellKnownTypes;
using Microsoft.Data.Sqlite;
using QsoRipper.Domain;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;
using QsoRipper.Engine.Storage.Sqlite;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class ActivationStorageTests
{
    private const string Station = "K7TST|W1AW|Field";

    private static ActivationSession Visit(string id, string station = Station, long seconds = 100) => new()
    {
        SessionId = id,
        StationContextId = station,
        StartOperationId = $"operation-{id}",
        StartedAt = new Timestamp { Seconds = seconds },
        Status = ActivationStatus.Active,
        Revision = 1,
    };

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task EnforcesUniqueStartsRevisionsAndStablePages(bool sqlite)
    {
        using var database = sqlite ? new SqliteStorageBuilder().InMemory().Build() : null;
        IActivationStore store = database is null ? new MemoryStorage() : database;
        var first = Visit("a");
        var second = Visit("b");
        var other = Visit("c", "K7TST|K7TST|Field", 50);
        Assert.True(await store.TryStartActivationAsync(first));
        Assert.False(await store.TryStartActivationAsync(second));
        Assert.Null(await store.GetActivationByOperationAsync(second.StartOperationId));
        other.StartOperationId = first.StartOperationId;
        Assert.False(await store.TryStartActivationAsync(other));
        other.StartOperationId = "different";
        Assert.True(await store.TryStartActivationAsync(other));
        Assert.Equal(other, await store.GetActiveActivationAsync(other.StationContextId));
        var closed = first.Clone();
        closed.Revision = 2;
        closed.Status = ActivationStatus.Closed;
        Assert.False(await store.TryTransitionActivationAsync(closed, 9));
        Assert.Equal(first, await store.GetActiveActivationAsync(Station));
        Assert.True(await store.TryTransitionActivationAsync(closed, 1));
        Assert.False(await store.TryTransitionActivationAsync(closed, 1));
        Assert.Equal(closed, await store.GetActivationByOperationAsync(first.StartOperationId));
        Assert.Null(await store.GetActiveActivationAsync(Station));
        Assert.True(await store.TryStartActivationAsync(second));
        var resumed = first.Clone();
        resumed.Revision = 3;
        Assert.False(await store.TryTransitionActivationAsync(resumed, 2));
        Assert.Equal(closed, await store.GetActivationAsync(first.SessionId));
        Assert.Equal(second, await store.GetActiveActivationAsync(Station));
        Assert.Equal(second, Assert.Single(await store.ListActivationsAsync(1, 0)));
        Assert.Equal([closed, other], await store.ListActivationsAsync(2, 1));
        Assert.Empty(await store.ListActivationsAsync(5, 3));
        closed.Notes = "client mutation";
        Assert.Empty((await store.GetActivationAsync("a"))!.Notes);
    }

    [Fact]
    public async Task IndependentConnectionsCannotBothStartAnActivation()
    {
        var directory = Directory.CreateTempSubdirectory("qsoripper-activation-");
        var path = Path.Combine(directory.FullName, "test.db");
        try
        {
            var builder = new SqliteStorageBuilder().Path(path);
            var gate = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            async Task<bool> Start(IActivationStore writer, string id)
            {
                await gate.Task;
                return await writer.TryStartActivationAsync(Visit(id));
            }

            ActivationSession winner;
            using (var left = builder.Build())
            using (var right = builder.Build())
            {
                var a = Start(left, "a");
                var b = Start(right, "b");
                gate.SetResult();
                var results = await Task.WhenAll(a, b);
                Assert.NotEqual(results[0], results[1]);
                winner = Visit(results[0] ? "a" : "b");
            }
            using var reopened = builder.Build();
            Assert.Equal(winner, await reopened.GetActiveActivationAsync(Station));
            Assert.Equal(winner, Assert.Single(await reopened.ListActivationsAsync(10, 0)));
        }
        finally
        {
            // Windows retains a handle to this fixture until its connection pool is empty.
            using var fixture = new SqliteConnection(new SqliteConnectionStringBuilder
            {
                DataSource = path,
                Mode = SqliteOpenMode.ReadWriteCreate,
            }.ConnectionString);
            SqliteConnection.ClearPool(fixture);
            directory.Delete(recursive: true);
        }
    }
}
