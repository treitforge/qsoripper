using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Input.Raw;
using Avalonia.Threading;
using Avalonia.VisualTree;
using QsoRipper.Domain;
using QsoRipper.Gui.Inspection;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Gui.Views;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

public sealed class PortableLoggingTests
{
    private static UxFixtureEngineClient Fixture() => new(new()) { Activities = new UxActivityClient() };

    [Fact]
    public void FailedCatalogUpdatesStayVisibleWithOrWithoutCachedSites()
    {
        var status = new ActivityCatalogStatus { LastError = "Source unavailable." };
        Assert.Contains("failed", ActivationPanelViewModel.CatalogText(status), StringComparison.Ordinal);
        Assert.Contains("offline", ActivationPanelViewModel.CatalogText(status), StringComparison.Ordinal);
        status.LocationCount = 45;
        status.Stale = true;
        var text = ActivationPanelViewModel.CatalogText(status);
        Assert.Contains("45", text, StringComparison.Ordinal);
        Assert.Contains("Stale", text, StringComparison.Ordinal);
        Assert.Contains("failed", text, StringComparison.Ordinal);
        status.Refreshing = true;
        Assert.Contains("Updating", ActivationPanelViewModel.CatalogText(status), StringComparison.Ordinal);
    }

    [Fact]
    public async Task OverlappingVisitChecksKeepTheLatestLocationOnTheOpenCard()
    {
        static GetActiveStationContextResponse Station(string grid) => new()
        {
            Context = new() { EffectiveActiveProfile = new() { StationCallsign = "K7TST", Grid = grid } },
        };

        var delayed = new TaskCompletionSource<GetActiveStationContextResponse>(TaskCreationOptions.RunContinuationsAsynchronously);
        var calls = 0;
        var engine = new MinimalEngineClient
        {
            Activities = new UxActivityClient(),
            ReadStation = _ => ++calls == 1 ? delayed.Task : Task.FromResult(Station("CN87")),
        };
        using var main = new MainWindowViewModel(engine);
        main.OpenQsoCardCommand.Execute(null);
        var card = Assert.IsType<FullQsoCardViewModel>(main.FullQsoCard);
        card.Comment = "Keep this draft";
        var first = main.RefreshActivationAsync();
        await main.RefreshActivationAsync();
        delayed.SetResult(Station("FN31"));
        await first;
        Assert.Equal("CN87", card.SnapshotGrid);
        Assert.Equal("Keep this draft", card.Comment);
        await main.RefreshActivationAsync();
        Assert.Equal(2, calls);
    }

    [Fact]
    public async Task VisitListKeepsActiveAndStoppedVisitsDistinctAndProtectsTheActiveOne()
    {
        var engine = Fixture();
        using var main = new MainWindowViewModel(engine);
        await main.RefreshActivationAsync();
        Assert.Contains("US-0001,US-0002", main.ActivationLabel, StringComparison.Ordinal);
        Assert.Contains("14 QSOs", main.ActivationLabel, StringComparison.Ordinal);
        Assert.Contains("Harbor Point", main.ActivationTip, StringComparison.Ordinal);
        using var panel = main.OpenActivationPanel()!;
        await panel.OpenAsync();
        Assert.True(panel.HasActive);
        Assert.False(panel.CanResume);
        Assert.Contains("Stale", panel.Catalog, StringComparison.Ordinal);
        Assert.IsType<UxActivityClient>(engine.Activities).ActiveCount = 15;
        await panel.RefreshCommand.ExecuteAsync(null);
        Assert.Contains("15 QSOs", panel.ActiveSummary, StringComparison.Ordinal);
        Assert.Contains("15 QSOs", panel.Detail, StringComparison.Ordinal);
        panel.SelectedVisit = panel.Visits[1];
        Assert.Contains("Stopped  SOTA", panel.Detail, StringComparison.Ordinal);
        Assert.Contains("00:32", panel.Detail, StringComparison.Ordinal);
        Assert.False(panel.CanResume);
        await panel.StartCommand.ExecuteAsync(null);
        Assert.Contains("Stop", panel.Message, StringComparison.Ordinal);
        Assert.Equal(panel.Visits[0].Session, panel.Active);
    }

    [Fact]
    public async Task ChangingSearchOrProgramResetsMatchesAndKeepsIndependentDrafts()
    {
        var engine = Fixture();
        var logger = new QsoLoggerViewModel(engine);
        using var panel = new ActivationPanelViewModel(engine.Activities!, logger, null);
        await panel.SearchCommand.ExecuteAsync(null);
        Assert.False(panel.HasSite);
        panel.Query = "harbor";
        await panel.SearchCommand.ExecuteAsync(null);
        panel.UseLocalCommand.Execute(null);
        panel.UseLocalCommand.Execute(null);
        Assert.Equal("US-0001", panel.References);
        panel.Query = "peak";
        Assert.False(panel.HasSite);
        panel.ProgramIndex = 1;
        Assert.Empty(panel.References);
        panel.References = "US-0011";
        Assert.True(panel.ReferenceHint.Invalid);
        Assert.Contains("one summit", panel.ReferenceHint.Description, StringComparison.Ordinal);
        await panel.SearchCommand.ExecuteAsync(null);
        panel.UseLocalCommand.Execute(null);
        Assert.Equal("W7O/CC-001,US-0011", panel.References);
        Assert.False(panel.ReferenceHint.Invalid);
        await Task.Delay(300);
        Assert.Contains("North Peak", panel.ReferenceHint.Description, StringComparison.Ordinal);
        logger.WorkedSites = "w7o/cc-002";
        panel.UseWorkedCommand.Execute(null);
        Assert.False(panel.UseWorkedRequested);
        Assert.Contains("one summit", panel.Message, StringComparison.Ordinal);
        panel.ProgramIndex = 0;
        Assert.Equal("US-0001", panel.References);
        Assert.False(panel.HasSite);
    }

    [Fact]
    public void WorkedSitesSuppressHomeGridSuggestionsAndKeepManualGridEdits()
    {
        var client = Fixture();
        var logger = new QsoLoggerViewModel(client) { Callsign = "W1AW" };
        var record = new CallsignRecord { Callsign = "W1AW", GridSquare = "FN31" };
        logger.AcceptLookupRecord(record);
        Assert.Equal("FN31", logger.LookupGrid);
        using var card = FullQsoCardViewModel.ForNew(client, logger);
        Assert.Equal("FN31", card.WorkedGrid);
        card.WorkedSites = "US-0001";
        Assert.Empty(card.WorkedGrid);
        card.WorkedGrid = "CN87";
        card.WorkedSites = "US-0011";
        Assert.Equal("CN87", card.WorkedGrid);
        logger.WorkedSites = "US-0001";
        logger.AcceptLookupRecord(record);
        Assert.Empty(logger.LookupGrid);
        using var next = FullQsoCardViewModel.ForNew(client, logger);
        Assert.Equal("US-0001", next.WorkedSites);
        Assert.Empty(next.WorkedGrid);
        logger.WorkedSites = "";
        Assert.Equal("FN31", logger.LookupGrid);
        logger.ClearCommand.Execute(null);
    }

    [Fact]
    public async Task InvalidInputCannotSaveOrChangeTheLinkAndLateHintsCannotReplaceAnError()
    {
        var client = Fixture();
        var logger = new QsoLoggerViewModel(client) { Callsign = "K1TST", WorkedSites = "US-0001" };
        logger.WorkedSites = "US-0001,";
        Assert.True(logger.WorkedSiteHint.Invalid);
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Contains("comma", logger.LogStatusText, StringComparison.Ordinal);
        Assert.Empty(logger.PendingOperations.Pending);
        using var card = FullQsoCardViewModel.ForEdit(client, new QsoRecord
        {
            WorkedCallsign = "W1AW",
            LocalId = "saved",
            MyPotaRefs = { "US-0012" },
            ActivationSessionId = "other",
        });
        using var panel = new ActivationPanelViewModel(client.Activities!, logger, card);
        await panel.OpenAsync();
        panel.PrepareLinkCommand.Execute("assign");
        Assert.True(panel.HasConfirmation);
        panel.SelectedVisit = panel.Visits[1];
        Assert.False(panel.HasConfirmation);
        card.LocalSites = "US-0003";
        panel.PrepareLinkCommand.Execute("detach");
        Assert.False(panel.HasConfirmation);
        Assert.Contains("Save", panel.Message, StringComparison.Ordinal);
        Assert.Equal("other", card.ActivityContact!.ActivationSessionId);
        await Task.Delay(300);
        Assert.Contains("comma", logger.WorkedSiteHint.Description, StringComparison.Ordinal);
        logger.ClearCommand.Execute(null);
    }

    [Fact]
    public void KeyboardShortcutsReturnToTheDraftAndWorkFromOtherCardTabs()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            if (Application.Current is null)
            { AppBuilder.Configure<App>().UseHeadless(new AvaloniaHeadlessPlatformOptions()).SetupWithoutStarting(); }
            var client = Fixture();
            using var main = new MainWindowViewModel(client);
            var window = new MainWindow { IsInspectionMode = true, DataContext = main, Width = 1024, Height = 640 };
            window.Show();
            window.Activate();
            try
            {
                Dispatcher.UIThread.RunJobs();
                var call = window.FindControl<TextBox>("LoggerCallsignBox")!;
                var worked = window.FindControl<TextBox>("LoggerWorkedSitesBox")!;
                call.Focus();
                window.KeyTextInput("K7TST");
                Key(window, PhysicalKey.G);
                Assert.True(worked.IsFocused);
                window.KeyTextInput("W7O/CC-001");
                Key(window, PhysicalKey.P);
                var panel = Assert.IsType<ActivationWindow>(Assert.Single(window.OwnedWindows));
                panel.Activate();
                Key(panel, PhysicalKey.F);
                Assert.True(panel.FindControl<TextBox>("SiteQuery")!.IsFocused);
                panel.KeyTextInput("harbor");
                Key(panel, PhysicalKey.Enter, RawInputModifiers.None);
                Assert.True(panel.FindControl<ListBox>("SiteResults")!.IsKeyboardFocusWithin);
                Key(panel, PhysicalKey.G);
                Assert.Empty(window.OwnedWindows);
                Assert.Equal("K7TST", main.Logger.Callsign);
                Assert.Equal("US-0001,W7O/CC-001", main.Logger.WorkedSites);
                Assert.True(worked.IsFocused);
                main.IsInspectorOpen = true;
                Dispatcher.UIThread.RunJobs();
                Key(window, PhysicalKey.P);
                panel = Assert.IsType<ActivationWindow>(Assert.Single(window.OwnedWindows));
                Key(panel, PhysicalKey.Escape, RawInputModifiers.None);
                Assert.Empty(window.OwnedWindows);
                main.IsInspectorOpen = false;
                main.OpenQsoCardCommand.Execute(null);
                Dispatcher.UIThread.RunJobs();
                var view = window.GetVisualDescendants().OfType<FullQsoCardView>().Single();
                var tabs = view.FindControl<TabControl>("CardTabs")!;
                tabs.SelectedIndex = 1;
                Dispatcher.UIThread.RunJobs();
                Key(window, PhysicalKey.G);
                Assert.Equal(0, tabs.SelectedIndex);
                Assert.True(view.FindControl<TextBox>("WorkedSitesBox")!.IsFocused);
                Assert.Equal("US-0001,W7O/CC-001", main.FullQsoCard!.WorkedSites);
                Key(window, PhysicalKey.P);
                panel = Assert.IsType<ActivationWindow>(Assert.Single(window.OwnedWindows));
                Key(panel, PhysicalKey.Escape, RawInputModifiers.None);
                Assert.Empty(window.OwnedWindows);
                Assert.True(view.FindControl<TextBox>("WorkedSitesBox")!.IsFocused);
            }
            finally
            { window.Close(); }
        });
    }

    [Fact]
    public void LiveSpotsKeyboardPreparesBothProgramsAndRestoresFocus()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            if (Application.Current is null)
            {
                AppBuilder.Configure<App>().UseHeadless(new AvaloniaHeadlessPlatformOptions()).SetupWithoutStarting();
            }
            using var main = new MainWindowViewModel(Fixture());
            var window = new MainWindow { IsInspectionMode = true, DataContext = main, Width = 1024, Height = 640 };
            window.Show();
            window.Activate();
            try
            {
                Dispatcher.UIThread.RunJobs();
                var call = window.FindControl<TextBox>("LoggerCallsignBox")!;
                call.Focus();
                Key(window, PhysicalKey.O);
                var spots = Assert.IsType<LiveSpotWindow>(Assert.Single(window.OwnedWindows));
                spots.Activate();
                var panel = Assert.IsType<LiveSpotPanelViewModel>(spots.DataContext);
                Key(spots, PhysicalKey.F5, RawInputModifiers.None);
                Assert.True(spots.FindControl<ListBox>("SpotList")!.IsKeyboardFocusWithin);
                Assert.True(panel.CanTune, panel.Notice);
                Key(spots, PhysicalKey.F6, RawInputModifiers.None);
                Assert.Contains("Tuned", panel.Notice, StringComparison.Ordinal);
                Assert.Empty(main.Logger.Callsign);
                Key(spots, PhysicalKey.Space, RawInputModifiers.None);
                Assert.True(panel.IncludeCompanion);
                Key(spots, PhysicalKey.Enter, RawInputModifiers.None);
                Assert.Empty(window.OwnedWindows);
                Assert.Equal("K7HNT/P", main.Logger.Callsign);
                Assert.Equal("US-0015,US-10000,W7O/CC-002", main.Logger.WorkedSites);
                Assert.True(call.IsFocused);
                Assert.Empty(main.Logger.PendingOperations.Pending);
                Key(window, PhysicalKey.O);
                spots = Assert.IsType<LiveSpotWindow>(Assert.Single(window.OwnedWindows));
                spots.Activate();
                Key(spots, PhysicalKey.Escape, RawInputModifiers.None);
                Assert.True(call.IsFocused);
                Assert.Equal("K7HNT/P", main.Logger.Callsign);
                main.Logger.ClearCommand.Execute(null);
            }
            finally
            {
                window.Close();
            }
        });
    }

    private static void Key(Window window, PhysicalKey key, RawInputModifiers modifiers = RawInputModifiers.Control)
    {
        window.KeyPressQwerty(key, modifiers);
        if (window.IsVisible)
        { window.KeyReleaseQwerty(key, modifiers); }
        Dispatcher.UIThread.RunJobs();
    }
}
