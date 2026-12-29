using System.Text;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class SotaSpotTests
{
    private const string Row = """
        {"activatorCallsign":"K7TST/P","callsign":"N0SPT","frequency":14.0625,"mode":"cw","timeStamp":"2026-12-29T03:59:00.661504Z","summitCode":"W7O/CC-001"}
        """;

    private static MatchSotaSpotResponse Match(params string[] rows) =>
        ManagedSotaSpotService.Match(Encoding.UTF8.GetBytes("[" + string.Join(",", rows) + "]"),
            new MatchSotaSpotRequest { Callsign = "k7tst/p", FrequencyHz = 14_062_500, Mode = "CW" },
            new DateTimeOffset(2026, 12, 29, 4, 0, 0, TimeSpan.Zero));

    [Fact]
    public void SummitAndStopTimesAreIndependentOfOrder()
    {
        const string stop = """
            {"activatorCallsign":"K7TST/P","timeStamp":"2026-12-29T03:59:01Z","summitCode":"W7O/CC-001","type":"QRT"}
            """;
        Assert.Equal("W7O/CC-001", Assert.Single(Match(Row, Row).References));
        Assert.Empty(Match(stop, Row).References);
        Assert.Equal("W7O/CC-002", Assert.Single(Match(Row, stop, Row.Replace("001", "002", StringComparison.Ordinal)).References));
    }

    [Theory]
    [InlineData("K7TST/P", "K7TST")]
    [InlineData("14.0625", "14062.5")]
    [InlineData("14.0625", "14.062501")]
    [InlineData("cw", "SSB")]
    [InlineData("03:59", "03:44")]
    [InlineData("03:59", "04:01")]
    [InlineData("W7O/CC-001", "IT-1128")]
    public void ExcludeOtherSpots(string field, string replacement) =>
        Assert.Empty(Match(Row.Replace(field, replacement, StringComparison.Ordinal)).References);
}
