using System.Net;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

public sealed class IsolatedIdempotencyConformanceTests
{
    [IsolatedMergeFact]
    public async Task IdempotentCreationSurvivesRetriesAndStorageChanges()
    {
        var root = Path.GetFullPath(RequiredEnvironment("QSORIPPER_MERGE_TEST_ROOT"));
        var config = Path.GetFullPath(RequiredEnvironment("QSORIPPER_MERGE_TEST_CONFIG"));
        var endpoint = new Uri(RequiredEnvironment("QSORIPPER_MERGE_TEST_ENDPOINT"));
        var expectedStorage = RequiredEnvironment("QSORIPPER_MERGE_TEST_STORAGE");
        Assert.True(IPAddress.TryParse(endpoint.Host, out var address) && IPAddress.IsLoopback(address));
        Assert.True(IsWithin(root, config));
        Assert.True(File.Exists(Path.Combine(root, ".merge-conformance-fixture")));

        using var channel = GrpcChannel.ForAddress(endpoint);
        var status = (await new SetupService.SetupServiceClient(channel)
            .GetSetupStatusAsync(new GetSetupStatusRequest())).Status;
        var runtime = (await new DeveloperControlService.DeveloperControlServiceClient(channel)
            .GetRuntimeConfigAsync(new GetRuntimeConfigRequest())).Snapshot;
        Assert.Equal(config, Path.GetFullPath(status.ConfigPath));
        Assert.Equal("K7TST", status.StationProfile.StationCallsign);
        Assert.Equal(expectedStorage, runtime.ActiveStorageBackend, ignoreCase: true);
        if (expectedStorage == "sqlite")
        {
            Assert.True(IsWithin(root, Path.GetFullPath(runtime.PersistenceLocation)));
        }

        var client = new LogbookService.LogbookServiceClient(channel);
        var identity = (await client.GetLogbookIdentityAsync(new GetLogbookIdentityRequest())).LogbookId;
        Assert.True(Guid.TryParse(identity, out var logbookId) && logbookId != Guid.Empty);

        var phase = Environment.GetEnvironmentVariable("QSORIPPER_ONCE_TEST_PHASE");
        if (phase is "seed" or "replay")
        {
            Assert.Equal("sqlite", expectedStorage);
            var statePath = Path.GetFullPath(RequiredEnvironment("QSORIPPER_ONCE_TEST_STATE"));
            Assert.True(IsWithin(root, statePath));
            if (phase == "seed")
            {
                var request = CreateRequest(identity, "K1ONCE");
                var response = await client.LogQsoOnceAsync(request);
                Assert.Equal(LogQsoOnceDisposition.Inserted, response.Disposition);
                await File.WriteAllBytesAsync(statePath, request.ToByteArray());
                await File.WriteAllTextAsync(statePath + ".id", response.LocalId);

                var purgedRequest = CreateRequest(identity, "K3PURGE");
                var purgedResponse = await client.LogQsoOnceAsync(purgedRequest);
                await client.DeleteQsoAsync(new DeleteQsoRequest { LocalId = purgedResponse.LocalId });
                var purgeRequest = new PurgeDeletedQsosRequest { Confirm = true };
                purgeRequest.LocalIds.Add(purgedResponse.LocalId);
                await client.PurgeDeletedQsosAsync(purgeRequest);
                await File.WriteAllBytesAsync(statePath + ".purged", purgedRequest.ToByteArray());
                await File.WriteAllTextAsync(statePath + ".purged.id", purgedResponse.LocalId);

                var rejectedRequest = CreateRequest(identity, "K4REJECT");
                rejectedRequest.Qso.WorkedLatitude = double.NaN;
                AssertRejected(await client.LogQsoOnceAsync(rejectedRequest));
                await File.WriteAllBytesAsync(statePath + ".rejected", rejectedRequest.ToByteArray());
            }
            else
            {
                var request = LogQsoOnceRequest.Parser.ParseFrom(await File.ReadAllBytesAsync(statePath));
                var expectedLocalId = await File.ReadAllTextAsync(statePath + ".id");
                Assert.Equal(request.ExpectedLogbookId, identity);
                var response = await client.LogQsoOnceAsync(request);
                Assert.Equal(LogQsoOnceDisposition.Replayed, response.Disposition);
                Assert.Equal(LogQsoOnceQsoState.Active, response.QsoState);
                Assert.Equal(expectedLocalId, response.LocalId);

                var purgedRequest = LogQsoOnceRequest.Parser.ParseFrom(await File.ReadAllBytesAsync(statePath + ".purged"));
                var purgedId = await File.ReadAllTextAsync(statePath + ".purged.id");
                Assert.Equal(purgedRequest.ExpectedLogbookId, identity);
                var purgedResponse = await client.LogQsoOnceAsync(purgedRequest);
                Assert.Equal(LogQsoOnceDisposition.Replayed, purgedResponse.Disposition);
                Assert.Equal(LogQsoOnceQsoState.Purged, purgedResponse.QsoState);
                Assert.Equal(purgedId, purgedResponse.LocalId);

                var rejectedRequest = LogQsoOnceRequest.Parser.ParseFrom(await File.ReadAllBytesAsync(statePath + ".rejected"));
                Assert.Equal(rejectedRequest.ExpectedLogbookId, identity);
                AssertRejected(await client.LogQsoOnceAsync(rejectedRequest));
                var altered = rejectedRequest.Clone();
                altered.Qso.Comment = "different request";
                var mismatch = await Assert.ThrowsAsync<RpcException>(async () => await client.LogQsoOnceAsync(altered));
                Assert.Equal(StatusCode.AlreadyExists, mismatch.StatusCode);
            }
            return;
        }
        Assert.True(string.IsNullOrEmpty(phase), "Unexpected idempotency test phase.");

        var rejected = CreateRequest(identity, "K4REJECT");
        rejected.Qso.WorkedLatitude = double.NaN;
        AssertRejected(await client.LogQsoOnceAsync(rejected));
        AssertRejected(await client.LogQsoOnceAsync(rejected.Clone()));
        var wrongBand = CreateRequest(identity, "K4REJECT");
        wrongBand.Qso.FrequencyHz = 7_100_000;
        AssertRejected(await client.LogQsoOnceAsync(wrongBand));
        AssertRejected(await client.LogQsoOnceAsync(wrongBand.Clone()));
        var reversed = CreateRequest(identity, "K4REJECT");
        reversed.Qso.UtcEndTimestamp = reversed.Qso.UtcTimestamp.Clone();
        reversed.Qso.UtcTimestamp.Nanos = 1;
        AssertRejected(await client.LogQsoOnceAsync(reversed));
        AssertRejected(await client.LogQsoOnceAsync(reversed.Clone()));
        using (var list = client.ListQsos(new ListQsosRequest { CallsignFilter = "K4REJECT" }))
        {
            Assert.False(await list.ResponseStream.MoveNext(CancellationToken.None));
        }

        var once = CreateRequest(identity, "K2ONCE");
        var results = await Task.WhenAll(
            client.LogQsoOnceAsync(once.Clone()).ResponseAsync,
            client.LogQsoOnceAsync(once.Clone()).ResponseAsync);
        Assert.Equal(results[0].LocalId, results[1].LocalId);
        Assert.Single(results, response => response.Disposition == LogQsoOnceDisposition.Inserted);
        Assert.Single(results, response => response.Disposition == LogQsoOnceDisposition.Replayed);
        Assert.All(results, response =>
        {
            Assert.Equal(LogQsoOnceQsoState.Active, response.QsoState);
            Assert.Equal(LogQsoOnceSyncState.NotRequested, response.QrzSyncState);
            Assert.Equal(LogQsoOnceSyncState.NotRequested, response.LotwSyncState);
        });
        using (var list = client.ListQsos(new ListQsosRequest { CallsignFilter = "K2ONCE" }))
        {
            var matches = new List<QsoRecord>();
            await foreach (var item in list.ResponseStream.ReadAllAsync())
            {
                matches.Add(item.Qso);
            }
            Assert.Equal(results[0].LocalId, Assert.Single(matches).LocalId);
        }

        var changed = once.Clone();
        changed.Qso.Comment = "different request";
        var changedError = await Assert.ThrowsAsync<RpcException>(async () => await client.LogQsoOnceAsync(changed));
        Assert.Equal(StatusCode.AlreadyExists, changedError.StatusCode);

        var wrongLogbook = once.Clone();
        wrongLogbook.ExpectedLogbookId = Guid.NewGuid().ToString("D");
        var wrongError = await Assert.ThrowsAsync<RpcException>(async () => await client.LogQsoOnceAsync(wrongLogbook));
        Assert.Equal(StatusCode.FailedPrecondition, wrongError.StatusCode);

        var savedId = results[0].LocalId;
        await client.DeleteQsoAsync(new DeleteQsoRequest { LocalId = savedId });
        var deleted = await client.LogQsoOnceAsync(once.Clone());
        Assert.Equal(savedId, deleted.LocalId);
        Assert.Equal(LogQsoOnceDisposition.Replayed, deleted.Disposition);
        Assert.Equal(LogQsoOnceQsoState.Deleted, deleted.QsoState);

        var purge = new PurgeDeletedQsosRequest { Confirm = true };
        purge.LocalIds.Add(savedId);
        await client.PurgeDeletedQsosAsync(purge);
        var purged = await client.LogQsoOnceAsync(once.Clone());
        Assert.Equal(savedId, purged.LocalId);
        Assert.Equal(LogQsoOnceDisposition.Replayed, purged.Disposition);
        Assert.Equal(LogQsoOnceQsoState.Purged, purged.QsoState);
    }

    private static LogQsoOnceRequest CreateRequest(string identity, string callsign) => new()
    {
        OperationId = Guid.NewGuid().ToString("D"),
        ExpectedLogbookId = identity,
        Qso = new QsoRecord
        {
            WorkedCallsign = callsign,
            Band = Band._20M,
            Mode = Mode.Cw,
            UtcTimestamp = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 4, 15, 12, 0, 0, TimeSpan.Zero)),
            Comment = "Isolated idempotency conformance",
            MyPotaRefs = { "US-9001", "K-0123" },
            PotaRefs = { "VE-5082@CA-AB", "US-10000" },
            MySotaRef = "W7W/KG-001",
            SotaRef = "G/LD-003",
            ExtraFields = { ["APP_Z"] = "\u03a9\nvalue", ["APP_A"] = string.Empty },
        },
    };

    private static void AssertRejected(LogQsoOnceResponse response)
    {
        Assert.Equal(LogQsoOnceDisposition.Rejected, response.Disposition);
        Assert.Empty(response.LocalId);
        Assert.Equal(LogQsoOnceQsoState.Unspecified, response.QsoState);
        Assert.Equal(LogQsoOnceSyncState.Unspecified, response.QrzSyncState);
        Assert.Equal(LogQsoOnceSyncState.Unspecified, response.LotwSyncState);
        Assert.False(response.HasQrzLogid);
        Assert.False(response.HasQrzSyncError);
        Assert.False(response.HasLotwSyncError);
    }

    private static string RequiredEnvironment(string name) =>
        Environment.GetEnvironmentVariable(name) ?? throw new InvalidOperationException($"Missing {name}.");

    private static bool IsWithin(string root, string path)
    {
        var relative = Path.GetRelativePath(root, path);
        return !Path.IsPathRooted(relative) && relative != ".." && !relative.StartsWith($"..{Path.DirectorySeparatorChar}", StringComparison.Ordinal);
    }
}
