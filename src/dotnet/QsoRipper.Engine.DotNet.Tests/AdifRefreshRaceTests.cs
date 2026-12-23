using System.Diagnostics.CodeAnalysis;
using System.Reflection;
using System.Text;
using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;
using QsoRipper.Engine.DotNet;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class AdifRefreshRaceTests
{
    [Fact]
    public async Task RefreshRetainsConcurrentEditsBeforeAndDuringConditionalWrite()
    {
        var inner = new MemoryStorage();
        var proxy = DispatchProxy.Create<ILogbookStore, RefreshRaceProxy>();
        var interceptor = (RefreshRaceProxy)proxy;
        interceptor.Inner = inner;
        var storage = new StorageWithProxy(inner, proxy);
        var config = Path.Combine(Path.GetTempPath(), "qsoripper-adif-race-" + Guid.NewGuid().ToString("N"), "config.toml");
        var state = new ManagedEngineState(config, storage);
        state.SaveSetup(new SaveSetupRequest { StationProfile = new StationProfile { ProfileName = "Test", StationCallsign = "K7TST" } });
        var id = state.LogQso(new LogQsoRequest
        {
            Qso = new QsoRecord
            {
                WorkedCallsign = "W1AW",
                Band = Band._20M,
                Mode = Mode.Cw,
                UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.Parse("2026-01-15T15:23:00Z", System.Globalization.CultureInfo.InvariantCulture)),
                Comment = "original",
                Notes = "old",
            },
        }).LocalId;
        interceptor.LocalId = id;
        interceptor.Armed = true;

        var result = state.ImportAdif(Encoding.UTF8.GetBytes(
            "<CALL:4>W1AW<QSO_DATE:8>20260115<TIME_ON:6>152300<BAND:3>20M<MODE:2>CW<NOTES:3>new<EOR>"), refresh: true);

        var stored = await inner.GetQsoAsync(id);
        Assert.NotNull(stored);
        Assert.Equal(1u, result.RecordsUpdated);
        Assert.Equal("new", stored.Notes);
        Assert.Equal("concurrent comment", stored.Comment);
        Assert.Equal("concurrent country", stored.WorkedCountry);
        Assert.True(interceptor.ConditionalWriteSeen);
    }

    [Theory]
    [InlineData(0)]
    [InlineData(1)]
    [InlineData(2)]
    public async Task RefreshSkipsQsoDeletedOrReidentifiedDuringImport(int mutation)
    {
        var inner = new MemoryStorage();
        var proxy = DispatchProxy.Create<ILogbookStore, RefreshRaceProxy>();
        var interceptor = (RefreshRaceProxy)proxy;
        interceptor.Inner = inner;
        var config = Path.Combine(Path.GetTempPath(), "qsoripper-adif-race-" + Guid.NewGuid().ToString("N"), "config.toml");
        var state = new ManagedEngineState(config, new StorageWithProxy(inner, proxy));
        state.SaveSetup(new SaveSetupRequest { StationProfile = new StationProfile { ProfileName = "Test", StationCallsign = "K7TST" } });
        var id = state.LogQso(new LogQsoRequest
        {
            Qso = new QsoRecord
            {
                WorkedCallsign = "W1AW",
                Band = Band._20M,
                Mode = Mode.Cw,
                UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.Parse("2026-01-15T15:23:00Z", System.Globalization.CultureInfo.InvariantCulture)),
                Notes = "old",
            },
        }).LocalId;
        interceptor.LocalId = id;
        interceptor.IdentityChange = true;
        interceptor.IdentityMutation = mutation;
        interceptor.Armed = true;

        var result = state.ImportAdif(Encoding.UTF8.GetBytes(
            "<CALL:4>W1AW<QSO_DATE:8>20260115<TIME_ON:6>152300<BAND:3>20M<MODE:2>CW<NOTES:3>new<EOR>"), refresh: true);

        var stored = await inner.GetQsoAsync(id);
        Assert.NotNull(stored);
        Assert.Equal(0u, result.RecordsUpdated);
        Assert.Equal(1u, result.RecordsSkipped);
        Assert.Equal("old", stored.Notes);
        if (mutation == 1)
        { Assert.NotNull(stored.DeletedAt); }
        else if (mutation == 2)
        { Assert.Equal(10, stored.UtcTimestamp.Seconds - 1768490580); }
        else
        { Assert.Equal("W2NEW", stored.WorkedCallsign); }
    }

    private sealed class StorageWithProxy(MemoryStorage inner, ILogbookStore logbook) : IEngineStorage
    {
        public ILogbookStore Logbook => logbook;
        public ILookupSnapshotStore LookupSnapshots => inner.LookupSnapshots;
        public string BackendName => inner.BackendName;
    }
}

public class RefreshRaceProxy : DispatchProxy
{
    public required MemoryStorage Inner { get; set; }
    public string LocalId { get; set; } = "";
    public bool Armed { get; set; }
    public bool IdentityChange { get; set; }
    public int IdentityMutation { get; set; }
    public bool ConditionalWriteSeen { get; private set; }

    [SuppressMessage("Reliability", "CA2012:Use ValueTasks correctly", Justification = "The proxy forwards the boxed result to the caller.")]
    protected override object? Invoke(MethodInfo? targetMethod, object?[]? args)
    {
        ArgumentNullException.ThrowIfNull(targetMethod);
        if (!ConditionalWriteSeen && targetMethod.Name == nameof(ILogbookStore.UpdateQsoIfUnchangedAsync))
        {
            ConditionalWriteSeen = true;
            var current = Inner.GetQsoAsync(LocalId).GetAwaiter().GetResult()!;
            current.WorkedCountry = "concurrent country";
            Inner.UpdateQsoAsync(current).GetAwaiter().GetResult();
        }
        var result = targetMethod.Invoke(Inner, args);
        if (Armed && targetMethod.Name == nameof(ILogbookStore.ListQsosAsync))
        {
            Armed = false;
            var current = Inner.GetQsoAsync(LocalId).GetAwaiter().GetResult()!;
            if (IdentityChange)
            {
                if (IdentityMutation == 1)
                { current.DeletedAt = Timestamp.FromDateTime(DateTime.UtcNow); }
                else if (IdentityMutation == 2)
                { current.UtcTimestamp.Seconds += 10; }
                else
                { current.WorkedCallsign = "W2NEW"; }
            }
            else
            { current.Comment = "concurrent comment"; }
            Inner.UpdateQsoAsync(current).GetAwaiter().GetResult();
        }
        return result;
    }
}
