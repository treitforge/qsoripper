using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Services;
using QsoRipper.Shared.Formatting;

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
        var check = new GetSpotContextRequest { Spot = first };
        var active = await client.GetSpotContextAsync(check, cancellationToken: ct);
        Assert.True(active.Current);
        Assert.False(active.TuningEnabled);
        Assert.Empty(active.RadioMode);
        Assert.Equal("W7O/CC-002", Assert.Single(active.Companion.References));
        var altered = first.Clone();
        altered.FrequencyHz++;
        Assert.False((await client.GetSpotContextAsync(new() { Spot = altered }, cancellationToken: ct)).Current);
        var unavailable = await Assert.ThrowsAsync<RpcException>(() =>
            client.TuneSpotAsync(new() { Spot = first }, cancellationToken: ct).ResponseAsync);
        Assert.Equal(StatusCode.FailedPrecondition, unavailable.StatusCode);
        var path = Path.Combine(root, "engine", "POTA.json");
        var bytes = await File.ReadAllBytesAsync(path, ct);
        try
        {
            await File.WriteAllTextAsync(path, "{", ct);
            Assert.Equal(first.Callsign, (await ReadUntil(true)).Callsign);
            Assert.False((await client.GetSpotContextAsync(check, cancellationToken: ct)).Current);
            var status = await client.GetSpotFeedStatusAsync(new GetSpotFeedStatusRequest(), cancellationToken: ct);
            Assert.Contains(status.Feeds, f => f.Source == SpotSource.Pota && f.Status == SpotFeedStatus.Error && f.LastSuccess != null);
            Assert.Contains(status.Feeds, f => f.Source == SpotSource.Sota && f.Status == SpotFeedStatus.Connected);
        }
        finally
        {
            await File.WriteAllBytesAsync(path, bytes, CancellationToken.None);
        }
        Assert.Equal(first.Callsign, (await ReadUntil(false)).Callsign);

        using var engine = new EngineGrpcService(channel);
        var sessions = new ActivationService.ActivationServiceClient(channel);
        var logger = new QsoLoggerViewModel(engine, null,
            new PendingQsoOperations(engine, Path.Combine(root, $"spot-pending-{Guid.NewGuid():N}")));
        var session = await engine.Activities.StartAsync(new StartActivationRequest
        {
            OperationId = Guid.NewGuid().ToString("D"),
            Program = ActivityProgram.Pota,
            References = { "US-0001", "W7O/CC-001" },
        }, ct);
        using var panel = new LiveSpotPanelViewModel(engine.Activities, logger);
        await panel.RefreshAsync();
        Assert.Equal("0 km", Assert.Single(panel.Rows, r =>
            r.Report.Source == SpotSource.Pota && r.Report.FrequencyHz == first.FrequencyHz).Direction);
        panel.Selected = Assert.Single(panel.Rows, r => r.Report.Callsign == first.Callsign && r.Report.Source == SpotSource.Sota);
        await panel.SelectionTask;
        Assert.True(panel.CanPair, panel.Detail);
        panel.IncludeCompanion = true;
        Assert.True(panel.Prepare(), panel.Notice);
        Assert.Equal("US-0015,US-10000,W7O/CC-002", logger.WorkedSites);
        Assert.Empty(await Contacts(sessions, session.SessionId));
        logger.FrequencyMhz = "14.062.505";
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.True(logger.Callsign.Length == 0, logger.LogStatusText);
        var saved = Assert.Single(await Contacts(sessions, session.SessionId));
        Assert.Equal(session.SessionId, saved.ActivationSessionId);
        Assert.Equal("US-0001", Assert.Single(saved.MyPotaRefs));
        Assert.Equal("W7O/CC-001", saved.MySotaRef);
        Assert.Equal(first.References, saved.PotaRefs);
        Assert.Equal("W7O/CC-002", saved.SotaRef);
        Assert.Equal(14_062_505UL, FrequencyFormatter.TransmitHz(saved));
        Assert.Equal(Mode.Cw, saved.Mode);
        var duplicate = await client.GetSpotContextAsync(check, cancellationToken: ct);
        Assert.True(duplicate.WorkedBefore && duplicate.WorkedThisVisit && duplicate.PossibleDuplicate);
        Assert.Equal(session.SessionId, duplicate.ActivationSessionId);
        await engine.Activities.TransitionAsync(session, false, ct);
        var later = await client.GetSpotContextAsync(check, cancellationToken: ct);
        Assert.False(later.WorkedThisVisit);
        Assert.True(later.PossibleDuplicate);
    }
}
