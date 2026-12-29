using System.Text.Json;
using Google.Protobuf.WellKnownTypes;
using QsoRipper.Cli.Commands;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Cli.Tests;

public sealed class SpotsCommandTests
{
    [Fact]
    public void FiltersAndFollowAreIndependentOfJson()
    {
        var args = CliArgumentParser.Parse(["spots", "dx", "--band", "20m", "--mode", "cw", "--call", "ja*", "--follow", "--json", "--max-age", "60", "--limit", "10"]);
        var (filter, follow) = SpotsCommand.Parse(args.RemainingArgs);
        Assert.True(follow && args.JsonOutput);
        Assert.Equal([SpotSource.DxCluster, SpotSource.DxWeb], filter.Sources.ToArray());
        Assert.Equal(Band._20M, filter.Band);
        Assert.Equal("CW", filter.Mode);
        Assert.Equal("JA*", filter.CallsignPattern);
        Assert.Equal(60U, filter.MaxAgeSeconds);
        Assert.Equal(10U, filter.Limit);
        Assert.Throws<FormatException>(() => SpotsCommand.Parse(["pota", "--limit", "1001"]));
        Assert.Throws<FormatException>(() => SpotsCommand.Parse(["sota", "--mode"]));
    }

    [Fact]
    public void JsonAndTableExposeUncertaintyAndStaleReports()
    {
        var snapshot = new SpotSnapshot
        {
            Feeds = { new SpotFeedHealth { Source = SpotSource.Pota, Status = SpotFeedStatus.Error } },
            Spots = { new Spot { Callsign = "K7TST/P", References = { "US-0001", "US-0002" },
                Mode = "CW", ModeInferred = true, Source = SpotSource.Pota, FrequencyHz = 14_062_500,
                Stale = true, SpottedAt = Timestamp.FromDateTime(DateTime.UnixEpoch) } },
        };
        string table = SpotsCommand.Render(snapshot, false);
        Assert.Contains("CW?", table, StringComparison.Ordinal);
        Assert.Contains("STALE US-0001,US-0002", table, StringComparison.Ordinal);
        Assert.Contains("14062.5", table, StringComparison.Ordinal);
        using var json = JsonDocument.Parse(SpotsCommand.Render(snapshot, true));
        Assert.True(json.RootElement.GetProperty("spots")[0].GetProperty("modeInferred").GetBoolean());
    }
}
