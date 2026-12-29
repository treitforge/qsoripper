using System.Net;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

public sealed partial class IsolatedActivityConformanceTests
{
    private const ActivityProgram Parks = ActivityProgram.Pota;
    private const ActivityProgram Summits = ActivityProgram.Sota;

    private static GrpcChannel ConnectToFixture(out string root)
    {
        root = Path.GetFullPath(Required("QSORIPPER_MERGE_TEST_ROOT"));
        var config = Path.GetFullPath(Required("QSORIPPER_MERGE_TEST_CONFIG"));
        var endpoint = new Uri(Required("QSORIPPER_MERGE_TEST_ENDPOINT"));
        Assert.True(IPAddress.TryParse(endpoint.Host, out var address) && IPAddress.IsLoopback(address));
        Assert.True(IsWithin(root, config));
        Assert.True(File.Exists(Path.Combine(root, ".merge-conformance-fixture")));
        return GrpcChannel.ForAddress(endpoint);
    }

    private static async Task VerifyFixture(GrpcChannel channel, string root)
    {
        var config = Path.GetFullPath(Required("QSORIPPER_MERGE_TEST_CONFIG"));
        var storage = Required("QSORIPPER_MERGE_TEST_STORAGE");
        var setup = (await new SetupService.SetupServiceClient(channel).GetSetupStatusAsync(new GetSetupStatusRequest())).Status;
        var control = new DeveloperControlService.DeveloperControlServiceClient(channel);
        var runtime = (await control.GetRuntimeConfigAsync(new GetRuntimeConfigRequest())).Snapshot;
        Assert.Equal(config, Path.GetFullPath(setup.ConfigPath));
        Assert.Equal("K7TST", setup.StationProfile.StationCallsign);
        Assert.Equal(storage, runtime.ActiveStorageBackend, ignoreCase: true);
        if (storage == "sqlite")
        {
            Assert.True(IsWithin(root, Path.GetFullPath(runtime.PersistenceLocation)));
        }

    }

    [IsolatedMergeFact]
    public async Task OfflineSitesAndStationHistorySurviveEngineSwitch()
    {
        using var channel = ConnectToFixture(out var root);
        await VerifyFixture(channel, root);
        var control = new DeveloperControlService.DeveloperControlServiceClient(channel);
        var catalog = new ActivityCatalogService.ActivityCatalogServiceClient(channel);
        var station = new StationProfileService.StationProfileServiceClient(channel);
        var log = new LogbookService.LogbookServiceClient(channel);
        var home = (await station.GetActiveStationContextAsync(new GetActiveStationContextRequest())).Context;
        Assert.Null(home.ActivityLocation);
        var phase = Environment.GetEnvironmentVariable("QSORIPPER_ONCE_TEST_PHASE");
        string? path = null;
        if (phase is "seed" or "replay")
        {
            path = Path.GetFullPath(Required("QSORIPPER_ONCE_TEST_STATE")) + ".activity";
            Assert.True(IsWithin(root, path));
        }

        foreach (var program in new[] { Parks, Summits })
        {
            var before = (await catalog.GetActivityCatalogStatusAsync(new GetActivityCatalogStatusRequest { Program = program })).Status;
            // Never permit the isolated test to trigger a network refresh.
            Assert.Equal(program == Parks ? "POTA CSV" : "SOTA CSV", before.Source);
            var status = (await catalog.RefreshActivityCatalogAsync(new RefreshActivityCatalogRequest { Program = program })).Status;
            Assert.Equal(program == Parks ? 5u : 3u, status.LocationCount);
            Assert.False(status.Stale);
            Assert.NotNull(status.LastSuccess);
            Assert.Equal(64, status.SourceVersion.Length);
            if (phase == "replay")
            {
                Assert.True(status.HasLastError);
                Assert.Equal(before.LastSuccess, status.LastSuccess);
                Assert.Equal(before.SourceVersion, status.SourceVersion);
            }
            else
            {
                Assert.False(status.HasLastError);
                Assert.True(before.Stale);
            }
        }
        await VerifySearch(catalog);
        if (phase == "replay")
        {
            var operation = LogQsoOnceRequest.Parser.ParseFrom(await File.ReadAllBytesAsync(path!));
            var replay = await log.LogQsoOnceAsync(operation);
            Assert.Equal(LogQsoOnceDisposition.Replayed, replay.Disposition);
            AssertSummit(await Get(log, replay.LocalId));
            return;
        }

        var selected = (await catalog.SelectActivityLocationAsync(new SelectActivityLocationRequest
        {
            Program = Parks,
            Reference = " us-0001 ",
        })).Context;
        Assert.Equal(home.PersistedActiveProfile, selected.PersistedActiveProfile);
        Assert.Equal("FN54VH", selected.EffectiveActiveProfile.Grid);
        Assert.Equal("US-0001", selected.ActivityLocation.Reference);
        Assert.Equal(44.31, selected.EffectiveActiveProfile.Latitude, 6);
        Assert.Equal(-68.2034, selected.EffectiveActiveProfile.Longitude, 6);
        Assert.Equal(selected.ActivityLocation, (await station.GetActiveStationContextAsync(new GetActiveStationContextRequest())).Context.ActivityLocation);
        Assert.Equal(selected.EffectiveActiveProfile, (await control.GetRuntimeConfigAsync(new GetRuntimeConfigRequest())).Snapshot.ActiveStationProfile);
        var nearby = (await catalog.NearbyActivitiesAsync(new NearbyActivitiesRequest { Program = Parks, RadiusKm = 2 })).Results;
        Assert.Equal(["US-0001", "XX-1234"], nearby.Select(s => s.Location.Reference).ToArray());
        Assert.False(nearby[0].HasBearingDegrees);
        Assert.Equal(1.11195, nearby[1].DistanceKm, 4);
        Assert.True(nearby[1].HasBearingDegrees);
        Assert.Equal(0, nearby[1].BearingDegrees, 5);

        var parkId = (await log.LogQsoAsync(new LogQsoRequest { Qso = Contact("W1PARK/P") })).LocalId;
        var parkContact = await Get(log, parkId);
        Assert.Equal("US-0001", Assert.Single(parkContact.MyPotaRefs));
        Assert.Empty(parkContact.PotaRefs);
        Assert.False(parkContact.HasWorkedGrid);
        Assert.Equal(selected.ActivityLocation, parkContact.StationSnapshot.ActivityLocation);
        Assert.Equal("FN54VH", parkContact.StationSnapshot.Grid);
        await VerifyHistoricalImport(log);

        await catalog.SelectActivityLocationAsync(new SelectActivityLocationRequest { Program = Summits, Reference = "w7o/cc-001" });
        var request = new LogQsoOnceRequest
        {
            OperationId = Guid.NewGuid().ToString("D"),
            ExpectedLogbookId = (await log.GetLogbookIdentityAsync(new GetLogbookIdentityRequest())).LogbookId,
            Qso = Contact("W1PEAK"),
        };
        var saved = await log.LogQsoOnceAsync(request);
        AssertSummit(await Get(log, saved.LocalId));
        if (phase == "seed")
        {
            await File.WriteAllBytesAsync(path!, request.ToByteArray());
            return; // Leave the location selected to test process restart.
        }

        var cleared = (await catalog.ClearActivityLocationAsync(new ClearActivityLocationRequest())).Context;
        Assert.Null(cleared.ActivityLocation);
        Assert.Equal(home.EffectiveActiveProfile, cleared.EffectiveActiveProfile);
        Assert.Equal(home.PersistedActiveProfile, cleared.PersistedActiveProfile);
        Assert.Equal(saved.LocalId, (await log.LogQsoOnceAsync(request)).LocalId);
        AssertSummit(await Get(log, saved.LocalId));
        parkContact.Comment = "Edited at home";
        parkContact.StationSnapshot.ActivityLocation = null;
        await log.UpdateQsoAsync(new UpdateQsoRequest { Qso = parkContact });
        Assert.Equal(selected.ActivityLocation, (await Get(log, parkId)).StationSnapshot.ActivityLocation);
        var homeId = (await log.LogQsoAsync(new LogQsoRequest { Qso = Contact("W1HOME") })).LocalId;
        var atHome = await Get(log, homeId);
        Assert.Null(atHome.StationSnapshot.ActivityLocation);
        Assert.Empty(atHome.MyPotaRefs);
        Assert.False(atHome.HasMySotaRef);
    }

    private static async Task VerifySearch(ActivityCatalogService.ActivityCatalogServiceClient catalog)
    {
        var lookup = await catalog.LookupActivityAsync(new LookupActivityRequest { Program = Parks, Reference = "us-0015@us-md" });
        Assert.Equal("US-0015@US-MD", lookup.Location.Reference);
        Assert.Equal("US-DC,US-MD,US-WV", lookup.Location.Region);
        Assert.Null((await catalog.LookupActivityAsync(new LookupActivityRequest { Program = Parks, Reference = "US-0015@US-AK" })).Location);
        var prefix = await catalog.SearchActivitiesAsync(new SearchActivitiesRequest { Program = Parks, Query = "us-00", Limit = 2 });
        Assert.Equal(["US-0001", "US-0002"], prefix.Locations.Select(s => s.Reference).ToArray());
        var byName = await catalog.SearchActivitiesAsync(new SearchActivitiesRequest { Program = Summits, Query = "MaRyS" });
        Assert.Equal("W7O/CC-001", Assert.Single(byName.Locations).Reference);
        var invalid = await Assert.ThrowsAsync<RpcException>(async () =>
            await catalog.SearchActivitiesAsync(new SearchActivitiesRequest { Program = Parks, Query = "X", Limit = 101 }));
        Assert.Equal(StatusCode.InvalidArgument, invalid.StatusCode);
        var missing = await Assert.ThrowsAsync<RpcException>(async () =>
            await catalog.SelectActivityLocationAsync(new SelectActivityLocationRequest { Program = Parks, Reference = "XX-1235" }));
        Assert.Equal(StatusCode.FailedPrecondition, missing.StatusCode);
    }

    private static async Task VerifyHistoricalImport(LogbookService.LogbookServiceClient log)
    {
        using var import = log.ImportAdif();
        const string adif = "<CALL:6>W1HIST<STATION_CALLSIGN:5>K7TST<QSO_DATE:8>20151212<TIME_ON:6>121212<BAND:3>20M<MODE:2>CW<POTA_REF:7>US-0002<EOR>";
        await import.RequestStream.WriteAsync(new ImportAdifRequest { Chunk = new AdifChunk { Data = ByteString.CopyFromUtf8(adif) } });
        await import.RequestStream.CompleteAsync();
        Assert.Equal(1u, (await import.ResponseAsync).RecordsImported);
        using var list = log.ListQsos(new ListQsosRequest { CallsignFilter = "W1HIST" });
        var rows = new List<QsoRecord>();
        await foreach (var item in list.ResponseStream.ReadAllAsync())
        {
            rows.Add(item.Qso);
        }
        var row = Assert.Single(rows);
        Assert.Null(row.StationSnapshot?.ActivityLocation);
        Assert.Empty(row.MyPotaRefs);
        Assert.False(row.HasWorkedGrid);
        Assert.Equal("US-0002", Assert.Single(row.PotaRefs));
    }

    private static QsoRecord Contact(string callsign) => new()
    {
        WorkedCallsign = callsign,
        UtcTimestamp = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 12, 1, 11, 11, 11, TimeSpan.Zero)),
        Mode = Mode.Cw,
        Band = Band._20M,
    };

    private static void AssertSummit(QsoRecord qso)
    {
        Assert.Equal("W7O/CC-001", qso.MySotaRef);
        Assert.Empty(qso.MyPotaRefs);
        var snapshot = qso.StationSnapshot;
        Assert.Equal("CN84FM", snapshot.Grid);
        Assert.Equal(1249, snapshot.AltitudeMeters);
        Assert.Equal("Marys Peak", snapshot.ActivityLocation.DisplayName);
        Assert.Equal("W7O/CC-001", snapshot.ActivityLocation.Reference);
        Assert.Equal(64, snapshot.ActivityLocation.SourceVersion.Length);
    }

    private static async Task<QsoRecord> Get(LogbookService.LogbookServiceClient client, string localId) =>
        (await client.GetQsoAsync(new GetQsoRequest { LocalId = localId })).Qso;

    private static string Required(string key) =>
        Environment.GetEnvironmentVariable(key) ?? throw new InvalidOperationException($"Missing {key}.");

    private static bool IsWithin(string root, string path)
    {
        var relative = Path.GetRelativePath(root, path);
        return !Path.IsPathRooted(relative) && relative != ".." && !relative.StartsWith($"..{Path.DirectorySeparatorChar}", StringComparison.Ordinal);
    }
}
