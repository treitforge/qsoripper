using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

public sealed partial class IsolatedActivityConformanceTests
{
    [IsolatedMergeFact]
    public async Task LiveSpotsReplaceFailedFeeds()
    {
        using var channel = ConnectToFixture(out var root);
        await VerifyFixture(channel, root);
        var client = new SpottingService.SpottingServiceClient(channel);
        var feed = await client.GetSpotFeedStatusAsync(new GetSpotFeedStatusRequest());
        Assert.Equal(4, feed.Feeds.Count);
        Assert.Contains(feed.Feeds, f => f.Source == SpotSource.DxCluster && f.Status == SpotFeedStatus.Disabled);
        var all = await client.GetSpotsAsync(new GetSpotsRequest());
        Assert.Equal(6, all.Snapshot.Spots.Count);
        Assert.Equal(2, all.Snapshot.Spots.Count(s => s.Callsign == "K7HNT/P" && s.FrequencyHz == 14_062_500));
        var sota = await client.GetSotaSpotsAsync(new GetSotaSpotsRequest { Filter = new SpotFilter { CallsignPattern = "W7*" } });
        var summit = Assert.Single(sota.Snapshot.Spots);
        Assert.Equal("W7O/CC-001", Assert.Single(summit.References));
        Assert.Equal(14_062_500UL, summit.FrequencyHz);
        var dx = await client.GetDxSpotsAsync(new GetDxSpotsRequest());
        Assert.Equal("JA1TST", Assert.Single(dx.Snapshot.Spots).Callsign);
        var invalid = await Assert.ThrowsAsync<RpcException>(() => client.GetSotaSpotsAsync(
            new GetSotaSpotsRequest { Filter = new SpotFilter { Sources = { SpotSource.Pota } } }).ResponseAsync);
        Assert.Equal(StatusCode.InvalidArgument, invalid.StatusCode);
        var missing = await client.GetPotaSpotsAsync(new GetPotaSpotsRequest { Filter = new SpotFilter { CallsignPattern = "W1*" } });
        Assert.Empty(Assert.Single(missing.Snapshot.Spots).Mode);
        var filter = new SpotFilter { Sources = { SpotSource.Pota }, CallsignPattern = "k?hn*/p", Mode = "cw", Band = Band._20M };
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(20));
        var ct = timeout.Token;
        using var stream = client.StreamSpots(new StreamSpotsRequest { Filter = filter }, cancellationToken: ct);
        async Task<Spot> ReadUntil(bool stale)
        {
            while (await stream.ResponseStream.MoveNext(ct))
            {
                var item = Assert.Single(stream.ResponseStream.Current.Snapshot.Spots);
                if (item.Stale == stale)
                {
                    return item;
                }
            }
            throw new InvalidDataException("Spot stream stopped.");
        }

        var first = await ReadUntil(false);
        Assert.Equal(["US-0015", "US-10000"], first.References.ToArray());
        Assert.True(first.ModeInferred);
        Assert.True(first.HasBearingDeg && first.HasDistanceKm);
        Assert.True(first.AgeSeconds >= 100);
        var path = Path.Combine(root, "engine", "POTA.json");
        var bytes = await File.ReadAllBytesAsync(path, ct);
        try
        {
            await File.WriteAllTextAsync(path, "{", ct);
            Assert.Equal(first.Callsign, (await ReadUntil(true)).Callsign);
            var status = await client.GetSpotFeedStatusAsync(new GetSpotFeedStatusRequest(), cancellationToken: ct);
            Assert.Contains(status.Feeds, f => f.Source == SpotSource.Pota && f.Status == SpotFeedStatus.Error && f.LastSuccess != null);
            Assert.Contains(status.Feeds, f => f.Source == SpotSource.Sota && f.Status == SpotFeedStatus.Connected);
        }
        finally
        {
            await File.WriteAllBytesAsync(path, bytes, CancellationToken.None);
        }
        Assert.Equal(first.Callsign, (await ReadUntil(false)).Callsign);
    }
}
