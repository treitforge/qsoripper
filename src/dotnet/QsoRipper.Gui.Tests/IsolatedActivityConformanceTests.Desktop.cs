using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Services;
using Sessions = QsoRipper.Services.ActivationService.ActivationServiceClient;

namespace QsoRipper.Gui.Tests;

public sealed partial class IsolatedActivityConformanceTests
{
    private static async Task VerifyDesktopActivationAsync(GrpcChannel channel, string root)
    {
        using var engine = new EngineGrpcService(channel);
        var visits = engine.Activities;
        var before = (await engine.GetActiveStationContextAsync()).Context;
        var logger = new QsoLoggerViewModel(engine, null,
            new PendingQsoOperations(engine, Path.Combine(root, $"desktop-pending-{Guid.NewGuid():N}")));
        using var panel = new ActivationPanelViewModel(visits, logger, null);
        await panel.OpenAsync();
        Assert.False(panel.HasActive);
        panel.ProgramIndex = 1;
        panel.Query = "marys";
        await panel.SearchCommand.ExecuteAsync(null);
        Assert.Equal("W7O/CC-001", Assert.Single(panel.Matches).Reference);
        panel.UseLocalCommand.Execute(null);
        await panel.StartCommand.ExecuteAsync(null);
        Assert.True(panel.HasActive, panel.Message);
        var summit = panel.Active!;
        Assert.Contains("Marys Peak", panel.ActiveLocation, StringComparison.Ordinal);
        var active = (await engine.GetActiveStationContextAsync()).Context;
        Assert.Equal(before.PersistedActiveProfile, active.PersistedActiveProfile);
        Assert.Equal(summit.StationSnapshot.ActivityLocation.Coordinates, CallsignCardViewModel.BuildOriginReference(active)?.Coordinates);

        var unavailable = false;
        using var main = new MainWindowViewModel(new MinimalEngineClient
        {
            Activities = visits,
            ReadStation = ct => unavailable ? throw new InvalidOperationException() : engine.GetActiveStationContextAsync(ct),
        }, logger.PendingOperations);
        await main.RefreshActivationAsync();
        main.OpenQsoCardCommand.Execute(null);
        var preview = Assert.IsType<FullQsoCardViewModel>(main.FullQsoCard);
        Assert.Equal(active.EffectiveActiveProfile.Grid, preview.SnapshotGrid);

        logger.Callsign = "W1GUI";
        logger.AcceptLookupRecord(new CallsignRecord { Callsign = logger.Callsign, GridSquare = "FN31" });
        logger.WorkedSites = "us-0015,us-0016 w7o/cc-002";
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.True(logger.WorkedSites.Length == 0, logger.LogStatusText);
        var row = Assert.Single(await Contacts(new Sessions(channel), summit.SessionId));
        AssertSummit(row);
        Assert.False(row.HasWorkedGrid);
        Assert.Equal("W7O/CC-002", row.SotaRef);
        Assert.Equal(["US-0015", "US-0016"], row.PotaRefs.ToArray());
        await panel.RefreshCommand.ExecuteAsync(null);
        Assert.Contains("1 QSO", panel.ActiveSummary, StringComparison.Ordinal);
        await panel.StopCommand.ExecuteAsync(null);
        Assert.True(panel.CanResume, panel.Message);
        unavailable = true;
        await main.RefreshActivationAsync();
        unavailable = false;
        await main.RefreshActivationAsync();
        Assert.Equal(before.EffectiveActiveProfile.Grid, preview.SnapshotGrid);
        await panel.ResumeCommand.ExecuteAsync(null);
        Assert.Equal(summit.SessionId, panel.Active?.SessionId);
        await panel.StopCommand.ExecuteAsync(null);
        var after = (await engine.GetActiveStationContextAsync()).Context;
        Assert.Equal(before.EffectiveActiveProfile, after.EffectiveActiveProfile);
        Assert.Equal(CallsignCardViewModel.BuildOriginReference(before), CallsignCardViewModel.BuildOriginReference(after));

        using var card = FullQsoCardViewModel.ForEdit(engine, row);
        card.Comment = "Keep draft through link changes";
        using var edit = new ActivationPanelViewModel(visits, logger, card);
        await edit.OpenAsync();
        Assert.Equal(summit.SessionId, edit.SelectedVisit?.Session.SessionId);
        edit.PrepareLinkCommand.Execute("detach");
        Assert.True(edit.HasConfirmation);
        await edit.ConfirmLinkCommand.ExecuteAsync(null);
        Assert.False(edit.CanDetach, edit.Message);
        Assert.Equal("W7O/CC-001", card.LocalSites);
        edit.References = "US-0001,US-0002";
        await edit.StartCommand.ExecuteAsync(null);
        Assert.True(edit.CanAssign, edit.Message);
        edit.PrepareLinkCommand.Execute("assign");
        await edit.ConfirmLinkCommand.ExecuteAsync(null);
        Assert.Equal("US-0001,US-0002,W7O/CC-001", card.LocalSites);
        Assert.Equal("Keep draft through link changes", card.Comment);
        card.WorkedSites = "US-0020";
        await card.SaveCommand.ExecuteAsync(null);
        Assert.True(card.LastCommittedQso is not null, card.StatusText);
        var assigned = Assert.Single(await Contacts(new Sessions(channel), edit.Active!.SessionId));
        Assert.Equal(row.LocalId, assigned.LocalId);
        Assert.Equal(row.StationSnapshot, assigned.StationSnapshot);
        Assert.Equal("US-0020", Assert.Single(assigned.PotaRefs));
        Assert.False(assigned.HasSotaRef);
        Assert.Equal(card.Comment, assigned.Comment);
        await edit.StopCommand.ExecuteAsync(null);
        Assert.False(edit.HasActive);
        string path = Path.Combine(root, $"desktop-{Guid.NewGuid():N}.adi");
        await edit.ExportAsync(path);
        var adif = await File.ReadAllTextAsync(path);
        Assert.Contains("W1GUI", adif, StringComparison.Ordinal);
        Assert.Contains("<MY_POTA_REF:15>US-0001,US-0002", adif, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("<MY_SOTA_REF:10>W7O/CC-001", adif, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("<POTA_REF:7>US-0020", adif, StringComparison.OrdinalIgnoreCase);
    }
}
