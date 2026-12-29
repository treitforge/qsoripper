using System.Text;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class PotaSpotTests
{
    private const string Row = """
        {"activator":"IW9FFI","frequency":"14250.0","mode":"SSB","spotTime":"2026-12-29T03:59:00","reference":"IT-1128"}
        """;

    private static MatchPotaSpotResponse Match(params string[] rows) =>
        ManagedPotaSpotService.Match(Encoding.UTF8.GetBytes("[" + string.Join(",", rows) + "]"),
            new MatchPotaSpotRequest { Callsign = "iw9ffi", FrequencyHz = 14_250_000, Mode = "SSB" },
            new DateTimeOffset(2026, 12, 29, 4, 0, 0, TimeSpan.Zero));

    [Fact]
    public void DistinctParksRemainAmbiguous()
    {
        Assert.Equal("IT-1128", Assert.Single(Match(Row, Row).References));
        Assert.Equal(2, Match(Row, Row.Replace("1128", "1129", StringComparison.Ordinal)).References.Count);
        Assert.Equal(2, Match(Row.Replace("{", "{\"otherReferences\":\"IT-1129\",", StringComparison.Ordinal)).References.Count);
    }

    [Theory]
    [InlineData("IW9FFI", "IW9FFI/P")]
    [InlineData("14250.0", "14250000")]
    [InlineData("14250.0", "14250.1")]
    [InlineData("SSB", "CW")]
    [InlineData("03:59:00", "03:45:00Z")]
    [InlineData("03:59:00", "04:00:01")]
    [InlineData("IT-1128", "invalid")]
    [InlineData("{", "{\"expire\":0,")]
    [InlineData("{", "{\"invalid\":true,")]
    public void SkipMismatches(string oldValue, string newValue) =>
        Assert.Empty(Match(Row.Replace(oldValue, newValue, StringComparison.Ordinal)).References);
}
