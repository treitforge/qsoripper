using Grpc.Core;
using QsoRipper.Cli.Commands;
using QsoRipper.Domain;

namespace QsoRipper.Cli.Tests;

public sealed class WorkedSiteTests
{
    [Theory]
    [InlineData("US-0001", ActivityProgram.Pota)]
    [InlineData("W7O/CC-001", ActivityProgram.Sota)]
    public async Task SelectedLocationFillsOnlyTheWorkedGrid(string reference, ActivityProgram program)
    {
        var selection = new WorkedSite();
        Assert.True(LogQsoCommand.TryBuildQso("W1AW/P", ["20m", "CW", "--no-enrich", "--worked-site", reference],
            out var qso, out var skipQrz, out _, out var error, selection), error);
        Assert.True(skipQrz);
        await selection.FillGridAsync(qso!, request =>
        {
            Assert.Equal(program, request.Program);
            Assert.Equal(reference, request.Reference);
            return Task.FromResult<ActivityLocation?>(new() { Program = program, Reference = reference, Grid = "CN84FM" });
        }, TextWriter.Null);
        Assert.Equal("CN84FM", qso!.WorkedGrid);
        Assert.False(qso.WorkedGridUnverified);
        Assert.Null(qso.StationSnapshot);
    }

    [Theory]
    [InlineData("FN31")]
    [InlineData("")]
    public async Task EditedOrClearedGridWinsOverSelection(string grid)
    {
        var qso = new QsoRecord { WorkedCallsign = "W1AW/8", PotaRefs = { "US-0002" } };
        var site = new WorkedSite();
        var enrich = false;
        Assert.True(UpdateQsoCommand.TryApplyUpdates(["--worked-site", "us-0001", "--grid", grid], qso,
            ref enrich, out var error, site: site), error);
        await site.FillGridAsync(qso, _ => throw new InvalidOperationException(), TextWriter.Null);
        Assert.Equal(grid, qso.WorkedGrid);
        Assert.Equal(["US-0002", "US-0001"], qso.PotaRefs.ToArray());
    }

    [Fact]
    public async Task ImportedGridAndWarningSurviveSelection()
    {
        var qso = new QsoRecord { WorkedCallsign = "W1AW/P", WorkedGrid = "EM10", WorkedGridUnverified = true };
        var site = new WorkedSite();
        Assert.True(site.TrySelect("US-0001", qso, out var error), error);
        await site.FillGridAsync(qso, _ => throw new InvalidOperationException(), TextWriter.Null);
        Assert.True(qso.WorkedGridUnverified);
        Assert.Equal("EM10", qso.WorkedGrid);
    }

    [Theory]
    [InlineData("missing")]
    [InlineData("unavailable")]
    [InlineData("different reference")]
    [InlineData("different call")]
    [InlineData("different program")]
    [InlineData("malformed grid")]
    [InlineData("missing grid")]
    [InlineData("manual edit")]
    public async Task UnusableLookupNeverAppliesAStaleGrid(string scenario)
    {
        var qso = new QsoRecord { WorkedCallsign = "W1AW/P" };
        var site = new WorkedSite();
        Assert.True(site.TrySelect("US-0001", qso, out var error), error);
        using var errors = new StringWriter(System.Globalization.CultureInfo.InvariantCulture);
        await site.FillGridAsync(qso, request =>
        {
            if (scenario == "unavailable")
            { throw new RpcException(new Status(StatusCode.Unavailable, "private detail")); }
            if (scenario == "different call")
            { qso.WorkedCallsign = "W1BBB"; }
            if (scenario == "manual edit")
            { qso.WorkedGrid = "EM10"; }
            return Task.FromResult<ActivityLocation?>(scenario == "missing" ? null : new ActivityLocation
            {
                Program = scenario == "different program" ? ActivityProgram.Sota : request.Program,
                Reference = scenario == "different reference" ? "US-0002" : request.Reference,
                Grid = scenario switch
                {
                    "malformed grid" => "ZZ99ZZ",
                    "missing grid" => "",
                    _ => "FN54VH",
                },
            });
        }, errors);
        Assert.Equal("US-0001", Assert.Single(qso.PotaRefs));
        Assert.Equal(scenario == "manual edit" ? "EM10" : "", qso.WorkedGrid);
        Assert.DoesNotContain("private detail", errors.ToString(), StringComparison.Ordinal);
    }

    [Fact]
    public void InvalidOrAmbiguousSelectionsFailBeforeLogging()
    {
        foreach (var args in new[] { new[] { "--worked-site" }, ["--worked-site", "invalid"],
            ["--worked-site", "US-0001", "--worked-site", "US-0002"] })
        {
            Assert.False(LogQsoCommand.TryBuildQso("W1AW/P", ["20m", "CW", .. args], out _, out _, out var error));
            Assert.NotNull(error);
        }
    }
}
