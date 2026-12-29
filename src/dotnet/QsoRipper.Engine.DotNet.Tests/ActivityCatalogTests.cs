using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Engine.Storage.Memory;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed partial class ActivityCatalogTests : IDisposable
{
    private const ActivityProgram Parks = ActivityProgram.Pota;
    private const ActivityProgram Summits = ActivityProgram.Sota;
    private readonly string _root = Directory.CreateTempSubdirectory("qsoripper-activity-").FullName;
    private static string Fixture(ActivityProgram program) => Path.Combine(AppContext.BaseDirectory,
        program == Parks ? "activity_pota.csv" : "activity_sota.csv");

    public void Dispose() => Directory.Delete(_root, recursive: true);

    [Fact]
    public void ProviderRowsKeepValidCoordinatesAndQuotedNames()
    {
        var now = new DateTimeOffset(2026, 12, 28, 0, 0, 0, TimeSpan.Zero);
        var parks = new ActivityIndex(ActivityProvider.Parse(Parks, "POTA CSV", File.ReadAllBytes(Fixture(Parks)), now));
        Assert.Equal(5, parks.Snapshot.Locations.Count);
        var cafe = Assert.Single(parks.Search("CAFÉ", 1));
        Assert.Equal("Café, \"The Pines\"", cafe.DisplayName);
        Assert.Equal("FN54VH", cafe.Grid);
        Assert.Equal("POTA CSV", cafe.Source);
        Assert.Equal(64, cafe.SourceVersion.Length);
        Assert.Null(parks.Lookup("XX-1235")!.Coordinates);
        Assert.Null(parks.Lookup("XX-1236"));
        Assert.NotNull(parks.Lookup("US-0015@US-MD"));
        Assert.Null(parks.Lookup("US-0015@US-NY"));
        Assert.Equal(2, parks.Search("US-00", 2).Count);
        var summits = new ActivityIndex(ActivityProvider.Parse(Summits, "SOTA CSV", File.ReadAllBytes(Fixture(Summits)), now));
        Assert.Equal(3, summits.Snapshot.Locations.Count);
        var peak = Assert.IsType<ActivityLocation>(summits.Lookup("W7O/CC-001"));
        Assert.Equal("USA - Oregon", peak.Association);
        Assert.Equal("CN84FM", peak.Grid);
        Assert.Equal(1249, peak.AltitudeMeters);
        Assert.Equal(peak, Assert.Single(summits.Search("W7O/CC-001", 1)));
        Assert.Equal(2, summits.Nearby(Geodesy.MaidenheadToGeoPoint("CN84"), 150, 2).Count);
        peak.DisplayName = "client mutation";
        Assert.Equal("Marys Peak", summits.Lookup("W7O/CC-001")!.DisplayName);
    }

    [Fact]
    public async Task StaleOfflineAndCorruptCachesAreRecoverable()
    {
        var clock = new TestClock();
        var input = Path.Combine(_root, "input.csv");
        ActivityCache Open() => new(Parks, _root, input, clock);
        var engine = Open();
        Assert.Null(await engine.IndexAsync());
        var missing = await engine.RefreshAsync();
        Assert.True(missing.Stale);
        Assert.Null(missing.LastSuccess);
        Assert.DoesNotContain(input, missing.LastError, StringComparison.Ordinal);
        File.Copy(Fixture(Parks), input);
        var fresh = await engine.RefreshAsync();
        Assert.False(fresh.HasLastError);
        Assert.False(fresh.Stale);
        Assert.Equal(fresh, await Open().StatusAsync());

        clock.Now = clock.Now.AddDays(8);
        var restarted = Open();
        Assert.True((await restarted.StatusAsync()).Stale);
        foreach (var bad in new[] { "bad,header\n1,2", "reference,name\n\"broken", new string('A', 4097), "\0", "" })
        {
            await File.WriteAllTextAsync(input, bad);
            var failed = await restarted.RefreshAsync();
            Assert.Equal(ActivityProvider.Invalid, failed.LastError);
            Assert.Equal(fresh.LastSuccess, failed.LastSuccess);
            Assert.Equal(5u, failed.LocationCount);
            Assert.NotNull((await restarted.IndexAsync())!.Lookup("US-0001"));
        }
        Assert.Equal(fresh.SourceVersion, (await Open().StatusAsync()).SourceVersion);
        var disk = Path.Combine(_root, "pota-v1.pb");
        var bytes = await File.ReadAllBytesAsync(disk);
        bytes[^1] ^= 1;
        await File.WriteAllBytesAsync(disk, bytes);
        var damaged = Open();
        Assert.Null(await damaged.IndexAsync());
        Assert.True((await damaged.StatusAsync()).HasLastError);
        File.Copy(Fixture(Parks), input, overwrite: true);
        Assert.False((await damaged.RefreshAsync()).HasLastError);
        Assert.False((await Open().StatusAsync()).Stale);
    }

    [Fact]
    public async Task RejectsInvalidRequestsAndKeepsHomeProfileIndependent()
    {
        using var catalog = new ActivityCatalog(new(Parks, _root, Fixture(Parks)), new(Summits, _root, Fixture(Summits)));
        var state = new ManagedEngineState(Path.Combine(_root, "config.toml"), new MemoryStorage());
        var service = new ManagedActivityCatalogGrpcService(state, catalog);
        var context = new ManagedEngineStateTests.TestServerCallContext();
        await Assert.ThrowsAsync<RpcException>(() => service.GetActivityCatalogStatus(new(), context));
        await Assert.ThrowsAsync<RpcException>(() => service.LookupActivity(new() { Program = Parks, Reference = "bad" }, context));
        Assert.Null((await service.LookupActivity(new() { Program = Parks, Reference = "US-0001" }, context)).Location);
        foreach (var query in new[] { "", new string('a', 129), "a\nb" })
        {
            await Assert.ThrowsAsync<RpcException>(() => service.SearchActivities(new() { Program = Parks, Query = query }, context));
        }
        foreach (double radius in new[] { 0.0, -1.0, 1001.0, double.NaN })
        {
            await Assert.ThrowsAsync<RpcException>(() => service.NearbyActivities(new() { Program = Parks, RadiusKm = radius }, context));
        }
        await Assert.ThrowsAsync<RpcException>(() => service.NearbyActivities(new() { Program = Parks, Origin = new GeoPoint { Latitude = 100 } }, context));
        await Assert.ThrowsAsync<RpcException>(() => service.NearbyActivities(new() { Program = Parks }, context));

        var status = (await service.RefreshActivityCatalog(new() { Program = Parks }, context)).Status;
        Assert.Equal(5u, status.LocationCount);
        var request = new SelectActivityLocationRequest { Program = Parks, Reference = "us-0001" };
        var noStation = await Assert.ThrowsAsync<RpcException>(() => service.SelectActivityLocation(request, context));
        Assert.Equal(StatusCode.FailedPrecondition, noStation.StatusCode);
        state.SaveStationProfile(new()
        {
            MakeActive = true,
            Profile = new StationProfile { ProfileName = "Home", StationCallsign = "K7TST", Grid = "CN87", County = "King" },
        });
        var home = state.GetActiveStationContext();
        var selected = (await service.SelectActivityLocation(request, context)).Context;
        Assert.Equal(home.PersistedActiveProfile, selected.PersistedActiveProfile);
        Assert.False(selected.EffectiveActiveProfile.HasCounty);
        Assert.Equal("FN54VH", selected.EffectiveActiveProfile.Grid);
        var nearby = (await service.NearbyActivities(new() { Program = Parks, RadiusKm = 2 }, context)).Results;
        Assert.Equal(2, nearby.Count);
        Assert.False(nearby[0].HasBearingDegrees);
        Assert.Equal(1.11195, nearby[1].DistanceKm, 4);
        Assert.Equal(0, nearby[1].BearingDegrees, 5);
        Assert.Equal(3, (await service.SearchActivities(new() { Program = Parks, Query = "national" }, context)).Locations.Count);
        var park = Save(state, new QsoRecord { WorkedCallsign = "W1AW/P" });
        Assert.Equal("US-0001", Assert.Single(park.MyPotaRefs));
        Assert.False(park.HasWorkedGrid);
        Assert.Equal(selected.ActivityLocation, park.StationSnapshot.ActivityLocation);
        var explicitRefs = Save(state, new QsoRecord { WorkedCallsign = "W1AW", MyPotaRefs = { "US-0002", "US-0001" } });
        Assert.Equal(["US-0002", "US-0001"], explicitRefs.MyPotaRefs.ToArray());
        Assert.Equal(home, (await service.ClearActivityLocation(new(), context)).Context);
        Assert.Equal(park, state.GetQso(park.LocalId));

        await catalog.Summits.RefreshAsync();
        await service.SelectActivityLocation(new() { Program = Summits, Reference = "w7o/cc-001" }, context);
        var summit = Save(state, new QsoRecord { WorkedCallsign = "W1PEAK" });
        Assert.Equal("W7O/CC-001", summit.MySotaRef);
        Assert.Equal(1249, summit.StationSnapshot.AltitudeMeters);
        state.SetSessionStationProfileOverride(new StationProfile { StationCallsign = "N7TEST", ProfileName = "Away" });
        Assert.Null(state.GetActiveStationContext().ActivityLocation);
    }

    private static QsoRecord Save(ManagedEngineState state, QsoRecord qso)
    {
        qso.Mode = Mode.Cw;
        qso.Band = Band._20M;
        qso.UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow);
        var result = state.LogQso(new LogQsoRequest { Qso = qso });
        return Assert.IsType<QsoRecord>(state.GetQso(result.LocalId));
    }

    private sealed class TestClock : TimeProvider
    {
        internal DateTimeOffset Now { get; set; } = new(2026, 12, 28, 0, 0, 0, TimeSpan.Zero);
        public override DateTimeOffset GetUtcNow() => Now;
    }
}
