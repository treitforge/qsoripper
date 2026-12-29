using Grpc.Core;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Services;
using QsoRipper.Shared.Portable;

namespace QsoRipper.Gui.Tests;

public sealed class WorkedSpotCheckTests
{
    private sealed class Feed : ISpotClient
    {
        internal MatchPotaSpotRequest? Query;
        internal readonly TaskCompletionSource<MatchSotaSpotResponse> Summit = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public Task<MatchSotaSpotResponse> MatchSummitAsync(MatchSotaSpotRequest query, CancellationToken ct) => Summit.Task;
        internal readonly TaskCompletionSource<MatchPotaSpotResponse> Reply = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public Task<MatchPotaSpotResponse> MatchSpotAsync(MatchPotaSpotRequest query, CancellationToken ct)
        {
            Query = query;
            return Reply.Task;
        }
    }

    [Fact]
    public async Task SummitCheckPreservesParkAndIgnoresSupersededResponse()
    {
        var feed = new Feed();
        var site = "";
        var check = new WorkedSpotCheck(() => feed, () => new("K1TST/P", "14.250", "SSB", site), value => site = value);
        var park = check.CheckCommand.ExecuteAsync(null);
        site = "US-0001";
        var summit = check.CheckSotaCommand.ExecuteAsync(null);
        feed.Summit.SetResult(new() { References = { "W7O/CC-001" } });
        await summit;
        feed.Reply.SetResult(new() { References = { "IT-1128" } });
        await park;
        Assert.Equal("US-0001,W7O/CC-001", site);
        Assert.Equal("SOTA spot matched.", check.Status);
    }

    [Fact]
    public async Task ManualSummitTakesPriorityOverPendingCheck()
    {
        var feed = new Feed();
        var site = "";
        var check = new WorkedSpotCheck(() => feed, () => new("K1TST/P", "14.250", "SSB", site), value => site = value);
        var pending = check.CheckSotaCommand.ExecuteAsync(null);
        site = "W7O/CC-002";
        feed.Summit.SetResult(new() { References = { "W7O/CC-001" } });
        await pending;
        Assert.Equal("W7O/CC-002", site);
    }

    [Fact]
    public async Task ExplicitCheckConvertsMhzAndAppliesOnePark()
    {
        var feed = new Feed();
        var site = "";
        var check = new WorkedSpotCheck(() => feed, () => new("IW9FFI", "14.250", "SSB", site), value => site = value);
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
        var check = new WorkedSpotCheck(() => feed, () => new("IW9FFI", mhz, "SSB", site), _ => Assert.Fail());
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
        var check = new WorkedSpotCheck(() => feed, () => new("IW9FFI", "14.250", "SSB", ""), _ => Assert.Fail());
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
