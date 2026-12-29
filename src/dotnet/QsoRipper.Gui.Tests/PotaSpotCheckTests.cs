using Grpc.Core;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Services;
using QsoRipper.Shared.Portable;

namespace QsoRipper.Gui.Tests;

public sealed class PotaSpotCheckTests
{
    private sealed class Feed : IPotaSpotClient
    {
        internal MatchPotaSpotRequest? Query;
        internal readonly TaskCompletionSource<MatchPotaSpotResponse> Reply = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public Task<MatchPotaSpotResponse> MatchSpotAsync(MatchPotaSpotRequest query, CancellationToken ct)
        {
            Query = query;
            return Reply.Task;
        }
    }

    [Fact]
    public async Task ExplicitCheckConvertsMhzAndAppliesOnePark()
    {
        var feed = new Feed();
        var site = "";
        var check = new PotaSpotCheck(() => feed, () => new("IW9FFI", "14.250", "SSB", site), value => site = value);
        Assert.Null(feed.Query);
        feed.Reply.SetResult(new() { References = { "IT-1128" } });
        await check.CheckCommand.ExecuteAsync(null);
        Assert.Equal(14_250_000UL, feed.Query!.FrequencyHz);
        Assert.Equal("IW9FFI", feed.Query.Callsign);
        Assert.Equal("SSB", feed.Query.Mode);
        Assert.Equal("IT-1128", site);
    }

    [Theory]
    [InlineData("14250000", "")]
    [InlineData("14.250", "IT-1129")]
    public async Task NoRequestForHzInMhzFieldOrManualSite(string mhz, string site)
    {
        var feed = new Feed();
        var check = new PotaSpotCheck(() => feed, () => new("IW9FFI", mhz, "SSB", site), _ => Assert.Fail());
        await check.CheckCommand.ExecuteAsync(null);
        Assert.Null(feed.Query);
        Assert.NotEmpty(check.Status);
    }

    [Theory]
    [InlineData("disabled")]
    [InlineData("ambiguous")]
    [InlineData("stale")]
    [InlineData("none")]
    public async Task UncertainResultsNeverApply(string scenario)
    {
        var feed = new Feed();
        var check = new PotaSpotCheck(() => feed, () => new("IW9FFI", "14.250", "SSB", ""), _ => Assert.Fail());
        var pending = check.CheckCommand.ExecuteAsync(null);
        switch (scenario)
        {
            case "disabled":
                feed.Reply.SetException(new RpcException(new Status(StatusCode.FailedPrecondition, "private")));
                break;
            case "ambiguous":
                feed.Reply.SetResult(new() { References = { "IT-1128", "IT-1129" } });
                break;
            case "stale":
                check.Reset();
                feed.Reply.SetResult(new() { References = { "IT-1128" } });
                break;
            default:
                feed.Reply.SetResult(new());
                break;
        }
        await pending;
        Assert.DoesNotContain("private", check.Status, StringComparison.Ordinal);
        Assert.Equal(scenario == "stale", string.IsNullOrEmpty(check.Status));
    }
}
