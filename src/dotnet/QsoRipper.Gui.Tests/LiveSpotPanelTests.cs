using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Gui.Inspection;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Services;
using QsoRipper.Shared.Portable;

namespace QsoRipper.Gui.Tests;

public sealed class LiveSpotPanelTests
{
    private static UxFixtureEngineClient Engine() => new(new()) { Activities = new UxActivityClient() };

    [Fact]
    public void CoincidentSitesStillShowDistanceWithoutAnInventedBearing()
    {
        var row = new LiveSpotRow(new Spot { DistanceKm = 0 });
        Assert.Equal("0 km", row.Direction);
    }

    [Fact]
    public async Task ExpiredReportDisablesTuningAndInvalidatesAPendingPair()
    {
        var engine = Engine();
        var logger = new QsoLoggerViewModel(engine);
        using var panel = new LiveSpotPanelViewModel(engine.Activities!, logger);
        await panel.RefreshAsync();
        panel.IncludeCompanion = true;
        panel.Selected!.Report.AgeSeconds = 900;
        Assert.False(panel.Prepare());
        panel.UpdateAge();
        Assert.Equal("Stale", panel.Selected.State);
        Assert.False(panel.CanTune || panel.CanPair || panel.IncludeCompanion);
        Assert.Contains("expired", panel.Notice, StringComparison.Ordinal);
        Assert.Empty(logger.Callsign);
        Assert.True(panel.Prepare());
        Assert.Equal("US-0015,US-10000", logger.WorkedSites);
        logger.ClearCommand.Execute(null);
    }

    [Fact]
    public async Task PrepareIsExplicitAndPreservesEditsAcrossRigPolls()
    {
        var engine = Engine();
        var logger = new QsoLoggerViewModel(engine);
        using var panel = new LiveSpotPanelViewModel(engine.Activities!, logger);
        await panel.RefreshAsync();
        Assert.Equal("POTA connected     SOTA connected", panel.FeedStatus);
        Assert.Contains("Worked before.", panel.Detail, StringComparison.Ordinal);
        Assert.True(panel.CanPair);
        Assert.False(panel.IncludeCompanion);
        Assert.True(panel.CanTune);
        await panel.TuneAsync();
        Assert.Contains("Tuned 14.062.500 MHz", panel.Notice, StringComparison.Ordinal);
        Assert.Empty(logger.Callsign);
        Assert.True(panel.Prepare());
        Assert.Equal("K7HNT/P", logger.Callsign);
        Assert.Equal("US-0015,US-10000", logger.WorkedSites);
        Assert.Equal("14.062.500", logger.FrequencyMhz);
        Assert.Equal("CW", logger.ModeLabel);
        Assert.Equal("599", logger.RstRcvd);
        Assert.Empty(logger.PendingOperations.Pending);
        logger.FrequencyMhz = "14.065.020";
        logger.SelectedModeIndex = 2;
        logger.WorkedSites = "US-0123,W7O/CC-001";
        var rig = new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            Band = Band._40M,
            Mode = Mode.Ssb,
            FrequencyHz = 7_155_000,
        };
        logger.ApplyRigSnapshot(rig);
        Assert.False(panel.Prepare());
        Assert.Equal("14.065.020", logger.FrequencyMhz);
        Assert.Equal("FT8", logger.ModeLabel);
        Assert.Equal("US-0123,W7O/CC-001", logger.WorkedSites);
        logger.ClearCommand.Execute(null);
        logger.ApplyRigSnapshot(rig);
        Assert.Equal("7.155.000", logger.FrequencyMhz);
    }

    [Fact]
    public async Task NewCardCanAddParksToASummitWithoutChangingTheLocalSite()
    {
        var engine = Engine();
        var logger = new QsoLoggerViewModel(engine);
        using var card = FullQsoCardViewModel.ForNew(engine, logger);
        card.LocalSites = "US-0055,W7O/CC-003";
        using var panel = new LiveSpotPanelViewModel(engine.Activities!, logger, card);
        await panel.RefreshAsync();
        panel.Selected = panel.Rows[1];
        Assert.True(panel.CanPair);
        panel.IncludeCompanion = true;
        Assert.True(panel.Prepare());
        Assert.Equal("K7HNT/P", card.WorkedCallsign);
        Assert.Equal("14.062.500", card.FrequencyMhz);
        Assert.Equal("CW", card.SelectedMode);
        Assert.Equal("599", card.RstSent);
        Assert.Equal("US-0015,US-10000,W7O/CC-002", card.WorkedSites);
        Assert.Equal("US-0055,W7O/CC-003", card.LocalSites);
        Assert.Empty(logger.Callsign);
        Assert.False(panel.Prepare());
        using var saved = FullQsoCardViewModel.ForEdit(engine, new QsoRecord { LocalId = "old", WorkedCallsign = "K7OLD" });
        using var edit = new LiveSpotPanelViewModel(engine.Activities!, logger, saved);
        await edit.RefreshAsync();
        Assert.False(edit.Prepare());
        Assert.Equal("K7OLD", saved.WorkedCallsign);
    }

    [Theory]
    [InlineData(3, "FT8", "W7O/CC-001", "No prior", true)]
    [InlineData(4, "SSB", "US-9034", "No mode", true)]
    [InlineData(5, "CW", "US-0455", "inferred", true)]
    [InlineData(6, "SSB", "W7W/LC-001", "Stale", false)]
    public async Task ReviewsUncertainReportsBeforePreparation(int index, string mode, string site, string warning, bool canTune)
    {
        var engine = Engine();
        var logger = new QsoLoggerViewModel(engine);
        using var panel = new LiveSpotPanelViewModel(engine.Activities!, logger);
        await panel.RefreshAsync();
        panel.IncludeCompanion = true;
        panel.Selected = panel.Rows[index];
        Assert.False(panel.IncludeCompanion);
        Assert.Equal(canTune, panel.CanTune);
        Assert.Contains(warning, panel.Detail, StringComparison.Ordinal);
        Assert.True(panel.Prepare());
        Assert.Equal(mode, logger.ModeLabel);
        Assert.Equal(site, logger.WorkedSites);
        Assert.Contains(warning, logger.Spot.Status, StringComparison.Ordinal);
        logger.ClearCommand.Execute(null);
    }

    private sealed class DelayedFeed : ISpotClient
    {
        internal readonly TaskCompletionSource<GetSpotContextResponse> First = new(TaskCreationOptions.RunContinuationsAsynchronously);
        internal int Writes;
        internal bool Withdraw;

        public async Task<SpotSnapshot> GetSpotsAsync(CancellationToken ct)
        {
            var snapshot = await new UxActivityClient().GetSpotsAsync(ct);
            if (Withdraw)
            {
                snapshot.Spots.RemoveAt(2);
            }
            return snapshot;
        }

        public Task<GetSpotContextResponse> GetSpotContextAsync(Spot spot, CancellationToken ct) =>
            spot.Callsign == "K7HNT/P" ? First.Task : Task.FromResult(new GetSpotContextResponse
            {
                Current = true,
                TuningEnabled = true,
                WorkedBefore = true,
                WorkedThisVisit = true,
                PossibleDuplicate = true,
            });

        public Task<TuneSpotResponse> TuneSpotAsync(Spot spot, CancellationToken ct)
        {
            Writes++;
            throw new RpcException(new Status(StatusCode.Unavailable, "Private error details"));
        }
    }

    [Fact]
    public async Task LateHistoryCannotOverrideSelectionAndFailedTuneNeverBlocksManualLogging()
    {
        var feed = new DelayedFeed();
        var logger = new QsoLoggerViewModel(Engine());
        using var panel = new LiveSpotPanelViewModel(feed, logger);
        await panel.RefreshAsync();
        var first = panel.SelectionTask;
        Assert.False(panel.CanTune);
        Assert.False(panel.Prepare());
        panel.Selected = panel.Rows[2];
        feed.First.SetResult(new());
        await first;
        Assert.Contains("Possible duplicate this visit.", panel.Detail, StringComparison.Ordinal);
        Assert.Equal(0, feed.Writes);
        await panel.TuneAsync();
        Assert.Equal(1, feed.Writes);
        Assert.DoesNotContain("Private", panel.Notice, StringComparison.Ordinal);
        Assert.True(panel.Prepare());
        Assert.Contains("Tune failed", logger.Spot.Status, StringComparison.Ordinal);
        Assert.Equal("N5TST", logger.Callsign);
        Assert.Equal("40m", logger.BandLabel);
        logger.ClearCommand.Execute(null);
        await panel.RefreshAsync();
        Assert.Equal("N5TST", panel.Selected?.Report.Callsign);
        feed.Withdraw = true;
        await panel.RefreshAsync();
        Assert.Null(panel.Selected);
        Assert.False(panel.Prepare());
        await panel.TuneAsync();
        Assert.Equal(1, feed.Writes);
    }
}
