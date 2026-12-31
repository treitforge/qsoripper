using System.Net;
using System.Net.Sockets;
using System.Text;
using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Engine.RigControl;
using QsoRipper.Engine.Storage.Memory;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class SpotSelectionTests
{
    private readonly DateTimeOffset _now = DateTimeOffset.UtcNow;
    private readonly ManagedEngineStateTests.TestServerCallContext _context = new();

    private Spot Park() => new()
    {
        Source = SpotSource.Pota,
        Callsign = "K7HNT/P",
        FrequencyHz = 14_062_500,
        Band = Band._20M,
        Mode = "CW",
        ModeInferred = true,
        SpottedAt = Timestamp.FromDateTimeOffset(_now.AddMinutes(-1)),
        References = { "US-0001", "US-0002" },
    };

    [Theory]
    [InlineData(null, false)]
    [InlineData("", false)]
    [InlineData("off", false)]
    [InlineData("0", false)]
    [InlineData("false", false)]
    [InlineData("2", false)]
    [InlineData("1", true)]
    [InlineData("TrUe", true)]
    public void RigControlRequiresExplicitPermission(string? value, bool expected) =>
        Assert.Equal(expected, ManagedEngineHostOptions.IsExplicitlyEnabled(value));

    [Fact]
    public void OnlyCurrentMatchingReportsAndVisitsQualify()
    {
        var source = SpotSelection.Validate(Park());
        var summit = source.Clone();
        summit.References.Clear();
        summit.References.Add("W7O/CC-001");
        summit.Source = SpotSource.Sota;
        summit.ModeInferred = false;
        var monitor = new SpotMonitor();
        monitor.Publish(SpotSource.Pota, [source]);
        monitor.Publish(SpotSource.Sota, [summit]);
        var row = new QsoRecord
        {
            WorkedCallsign = "k7hnt/p",
            Band = source.Band,
            Mode = Mode.Cw,
            ActivationSessionId = "here",
            PotaRefs = { "US-0001" },
            UtcTimestamp = Timestamp.FromDateTimeOffset(_now),
        };
        GetSpotContextResponse Check(Spot selected, string? session) =>
            SpotSelection.Context(monitor, selected, [row], session, true, _now);

        var target = Check(source, "here");
        Assert.True(target.WorkedBefore && target.WorkedThisVisit && target.PossibleDuplicate && target.Current);
        Assert.Empty(target.RadioMode);
        Assert.Equal(summit.References, target.Companion.References);
        Assert.Equal("CW", Check(summit, null).RadioMode);
        Assert.True(Check(source, null).PossibleDuplicate);
        Assert.False(Check(source, "elsewhere").PossibleDuplicate);
        var other = summit.Clone();
        other.References[0] = "W7O/CC-009";
        monitor.Publish(SpotSource.Sota, [summit, other]);
        Assert.Null(Check(source, null).Companion);
        var changed = source.Clone();
        changed.FrequencyHz++;
        Assert.False(Check(changed, null).Current);
        Assert.False(SpotSelection.Context(monitor, source, [], null, true, _now.AddMinutes(15)).Current);
        monitor.Status(SpotSource.Pota, SpotFeedStatus.Error);
        Assert.False(Check(source, null).Current);
        Assert.Throws<RpcException>(() => SpotSelection.Validate(new Spot()));
        Assert.Throws<RpcException>(() => SpotSelection.Validate(null));
    }

    [Theory]
    [InlineData("tx")]
    [InlineData("split")]
    [InlineData("rejected")]
    [InlineData("lost")]
    [InlineData("ok")]
    [InlineData("inferred")]
    public async Task ExplicitTuneUsesOnlyCheckedRadioCommands(string scenario)
    {
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(8));
        var ct = cts.Token;
        using var server = new TcpListener(IPAddress.Loopback, 0);
        server.Start();
        var provider = new RigctldProvider("127.0.0.1", ((IPEndPoint)server.LocalEndpoint).Port, TimeSpan.FromSeconds(4));
        await Assert.ThrowsAsync<RigControlException>(() => provider.TuneAsync(14_250_000, "CW\nT 1", ct));
        var rig = new RigControlMonitor(provider, TimeSpan.FromMilliseconds(100));
        var state = new ManagedEngineState(Path.Combine(Path.GetTempPath(), Path.GetRandomFileName()), new MemoryStorage(), null, rig);
        var feed = new SpotMonitor { TuningEnabled = true };
        var svc = new ManagedSpottingService(feed, state);
        var item = Park();
        item.ModeInferred = scenario == "inferred";
        var request = new TuneSpotRequest { Spot = item };
        var disabled = new ManagedSpottingService(new SpotMonitor(), state);
        Assert.Equal(StatusCode.FailedPrecondition, (await Assert.ThrowsAsync<RpcException>(() => disabled.TuneSpot(request, _context))).StatusCode);
        Assert.Equal(StatusCode.FailedPrecondition, (await Assert.ThrowsAsync<RpcException>(() => svc.TuneSpot(request, _context))).StatusCode);
        feed.Publish(SpotSource.Pota, [item]);
        var operation = svc.TuneSpot(request, _context);
        using var radio = await server.AcceptTcpClientAsync(ct);
        var stream = radio.GetStream();
        using var reader = new StreamReader(stream, Encoding.ASCII, leaveOpen: true);
        async Task ReplyAsync(string command, string response)
        {
            Assert.Equal(command, await reader.ReadLineAsync(ct));
            await stream.WriteAsync(Encoding.ASCII.GetBytes(response), ct);
        }
        await ReplyAsync("t", scenario == "tx" ? "1\n" : "0\n");
        if (scenario != "tx")
        {
            await ReplyAsync("s", scenario == "split" ? "1\nVFOB\n" : "0\nVFOA\n");
        }
        if (scenario is not ("tx" or "split"))
        {
            await ReplyAsync("F 14062500", scenario == "rejected" ? "RPRT -1\n" : scenario == "lost" ? "" : "RPRT 0\n");
        }
        if (scenario == "ok")
        {
            await ReplyAsync("M CW 0", "RPRT 0\n");
        }
        if (scenario == "lost")
        {
            radio.Close();
        }
        if (scenario is "ok" or "inferred")
        {
            var result = await operation;
            Assert.Equal(item.FrequencyHz, result.FrequencyHz);
            Assert.Equal(scenario == "ok" ? "CW" : "", result.RadioMode);
        }
        else
        {
            Assert.Equal(StatusCode.Unavailable, (await Assert.ThrowsAsync<RpcException>(() => operation)).StatusCode);
        }
        Assert.False(server.Pending());
    }
}
