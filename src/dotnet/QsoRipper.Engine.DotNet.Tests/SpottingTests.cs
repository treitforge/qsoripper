using System.Globalization;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class SpottingTests
{
    private static readonly DateTimeOffset Now = new(2026, 12, 29, 0, 1, 0, TimeSpan.Zero);
    private const string Parks = """
        [{"activator":"k7tst/p","frequency":"14062.5","reference":"us-0001","otherReferences":"US-0002,US-0001,abc","spotTime":"2026-12-29T00:00:00","comments":"\u001bCW now","spotter":"K7ABC","parkName":"West","grid6":"CN87AA"},
        {"activator":"K7TST","frequency":7060,"reference":"US-0001","spotTime":"2026-12-29T00:00:10Z","comments":"SSB then CW"},
        {"activator":"K7TST","frequency":7060,"reference":"US-0001","spotTime":"2026-12-29T00:00:10Z","expire":0}]
        """;
    private const string Summits = """
        [{"type":"QRT","activatorCallsign":"K7TST/P","summitCode":"W7O/CC-001","timeStamp":"2026-12-29T00:00:20Z"},
        {"activatorCallsign":"K7TST/P","summitCode":"W7O/CC-001","timeStamp":"2026-12-29T00:00:10Z","frequency":"14.0625"},
        {"activatorCallsign":"K7TST/P","summitCode":"W7O/CC-002","timeStamp":"2026-12-29T00:00:05Z","frequency":"14.0625","mode":"cw","latitude":48,"longitude":-122}]
        """;
    private const string Dx = """
        {"ok":true,"spots":[{"callsign":"JA1TST","source":"cluster","frequency_mhz":14.0625,"spotted_utc":"2026-12-29T00:00:15Z","comment":"cw"}]}
        """;

    [Fact]
    public void InvalidTextInAFeedIsARecoverableParseError()
    {
        var malformed = Parks.Replace("West", @"\ud800", StringComparison.Ordinal);
        Assert.Throws<JsonException>(() => SpotParser.ReadFeed(SpotSource.Pota, Encoding.UTF8.GetBytes(malformed), Now));
    }

    [Fact]
    public void PortableFieldsModeAndQrt()
    {
        var parks = SpotParser.ReadFeed(SpotSource.Pota, Encoding.UTF8.GetBytes(Parks), Now);
        Assert.Equal(2, parks.Count);
        var first = parks[0];
        Assert.Equal("K7TST/P", first.Callsign);
        Assert.Equal(["US-0001", "US-0002"], first.References.ToArray());
        Assert.Equal(14_062_500UL, first.FrequencyHz);
        Assert.Equal("CW", first.Mode);
        Assert.True(first.ModeInferred);
        Assert.Equal("CW now", first.Comment);
        Assert.NotNull(first.Position);
        Assert.Equal("West", first.SiteName);
        Assert.Empty(parks[1].Mode);
        var summit = Assert.Single(SpotParser.ReadFeed(SpotSource.Sota, Encoding.UTF8.GetBytes(Summits), Now));
        Assert.Equal("W7O/CC-002", Assert.Single(summit.References));
        Assert.Equal(first.FrequencyHz, summit.FrequencyHz);
        Assert.False(summit.ModeInferred);
        Assert.Equal(48, summit.Position.Latitude);
        Assert.Throws<JsonException>(() => SpotParser.ReadFeed(SpotSource.DxWeb, "{}"u8.ToArray(), Now));
        Assert.Throws<JsonException>(() => SpotParser.ReadFeed(SpotSource.Pota, "{}"u8.ToArray(), Now));
    }

    [Fact]
    public void FilteringStaleStatusAgeAndDistance()
    {
        var monitor = new SpotMonitor();
        var changed = monitor.Changed;
        monitor.Publish(SpotSource.DxWeb, SpotParser.ReadFeed(SpotSource.DxWeb, Encoding.UTF8.GetBytes(Dx), Now));
        monitor.Publish(SpotSource.DxCluster, [
            SpotParser.Cluster("DX de W1ABC: 14062.5 JA1TST CQ CW 2359Z", Now)!,
            SpotParser.Cluster("DX de W1ABC: 7060 JA1TST 2359Z CW", Now)!,
        ]);
        Assert.Null(SpotParser.Cluster("DX de W1ABC: 7060 JA1TST 2360Z CW", Now));
        Assert.True(changed.IsCompletedSuccessfully);
        var all = SpotMonitor.Validate(null);
        Assert.Equal(2, monitor.Snapshot(all, null, Now).Spots.Count);
        var query = SpotMonitor.Validate(new SpotFilter { Mode = "cw", Band = Band._20M, CallsignPattern = "ja?T*" });
        Assert.False(Assert.Single(monitor.Snapshot(query, null, Now).Spots).Stale);
        monitor.Status(SpotSource.DxWeb, SpotFeedStatus.Error, "Unavailable");
        Assert.True(Assert.Single(monitor.Snapshot(query, null, Now).Spots).Stale);
        Assert.Empty(monitor.Snapshot(all, null, Now.AddHours(1)).Spots);
        Assert.Throws<RpcException>(() => SpotMonitor.Validate(new SpotFilter { Limit = 1001 }));
        Assert.Throws<RpcException>(() => SpotMonitor.Validate(new SpotFilter { Sources = { SpotSource.Pota } }, SpotSource.Sota));
        monitor.Publish(SpotSource.Sota, SpotParser.ReadFeed(SpotSource.Sota, Encoding.UTF8.GetBytes(Summits), Now));
        var from = new GeoPoint { Latitude = 47, Longitude = -122 };
        var item = Assert.Single(monitor.Snapshot(SpotMonitor.Validate(null, SpotSource.Sota), from, Now).Spots);
        Assert.InRange(item.DistanceKm, 110d, 112d);
        Assert.True(item.HasBearingDeg);
        Assert.Equal(0, item.BearingDeg);
    }

    [Fact]
    public async Task PollHostsAndTelnetLoginAreIndependent()
    {
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        var ct = cts.Token;
        using var server = new TcpListener(IPAddress.Loopback, 0);
        server.Start();
        var port = ((IPEndPoint)server.LocalEndpoint).Port;
        var settings = new Dictionary<string, string>(StringComparer.Ordinal)
        {
            ["SPOTTING_DX_CLUSTER_ENABLED"] = "true",
            ["SPOTTING_DX_CLUSTER_CALLSIGN"] = "K7TST",
            ["SPOTTING_DX_CLUSTER_ADDRESS"] = "127.0.0.1",
            ["SPOTTING_DX_CLUSTER_PORT"] = port.ToString(CultureInfo.InvariantCulture),
            ["SPOTTING_SOTA_ENABLED"] = "1",
            ["SPOTTING_SOTA_FILE"] = Path.Combine(Path.GetTempPath(), Path.GetRandomFileName()),
        };
        var monitor = new SpotMonitor();
        using var worker = new SpotProviders(monitor, name => settings.GetValueOrDefault(name));
        await worker.StartAsync(ct);
        using var client = await server.AcceptTcpClientAsync(ct);
        var stream = client.GetStream();
        var data = new byte[7];
        await stream.ReadExactlyAsync(data, ct);
        Assert.Equal("K7TST\r\n", Encoding.ASCII.GetString(data));
        await stream.WriteAsync(new byte[] { 255, 251, 1 }, ct);
        var reply = new byte[3];
        await stream.ReadExactlyAsync(reply, ct);
        Assert.Equal(new byte[] { 255, 254, 1 }, reply);
        string line = FormattableString.Invariant($"DX de WA1ABC: 14250.2 JA1XYZ SSB {DateTime.UtcNow:HHmm}Z\r\n");
        await stream.WriteAsync(Encoding.ASCII.GetBytes(line), ct);
        while (true)
        {
            var change = monitor.Changed;
            var snapshot = monitor.Snapshot(SpotMonitor.Validate(null), null, DateTimeOffset.UtcNow);
            if (snapshot.Spots.Count > 0 && snapshot.Feeds.Any(f => f.Source == SpotSource.Sota && f.Status == SpotFeedStatus.Error))
            {
                Assert.Equal(14_250_200UL, Assert.Single(snapshot.Spots).FrequencyHz);
                Assert.Contains(snapshot.Feeds, f => f.Source == SpotSource.Pota && f.Status == SpotFeedStatus.Disabled);
                break;
            }
            await change.WaitAsync(ct);
        }
        await worker.StopAsync(ct);
    }

    [Theory]
    [InlineData(SpotSource.Pota, Parks, 2)]
    [InlineData(SpotSource.Sota, Summits, 1)]
    [InlineData(SpotSource.DxWeb, Dx, 1)]
    public async Task PollFromHttp(SpotSource source, string data, int count)
    {
        using var handler = new Handler(data);
        using var http = new HttpClient(handler);
        var bytes = await SpotFeed.LoadAsync(new Uri("https://example.invalid/"), null, CancellationToken.None, http);
        Assert.Equal(count, SpotParser.ReadFeed(source, bytes, Now).Count);
    }

    private sealed class Handler(string data) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken) =>
            Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent(data) });
    }
}
