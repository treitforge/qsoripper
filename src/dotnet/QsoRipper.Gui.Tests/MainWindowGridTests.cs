using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Input.Raw;
using Avalonia.Threading;
using Avalonia.VisualTree;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Gui.Views;

namespace QsoRipper.Gui.Tests;

public sealed class MainWindowGridTests
{
    [Fact]
    public void FullCardDoesNotLogTheDraftBehindIt()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            if (Application.Current is null)
            {
                AppBuilder.Configure<App>().UseHeadless(new AvaloniaHeadlessPlatformOptions()).SetupWithoutStarting();
            }

            var engine = new QsoLoggerEnrichmentTests.FakeEngineClient();
            using var vm = new MainWindowViewModel(engine, new PendingQsoOperations(engine));
            var window = new MainWindow { IsInspectionMode = true, DataContext = vm };
            try
            {
                window.Show();
                window.Activate();
                vm.Logger.Callsign = "K1FIRST";
                vm.OpenQsoCardCommand.Execute(null);
                var card = Assert.IsType<FullQsoCardViewModel>(vm.FullQsoCard);
                card.WorkedCallsign = "K2CARD";
                Dispatcher.UIThread.RunJobs();
                window.GetVisualDescendants().OfType<FullQsoCardView>().Single().FocusInitialField();
                window.KeyPressQwerty(PhysicalKey.F10, RawInputModifiers.None);
                window.KeyReleaseQwerty(PhysicalKey.F10, RawInputModifiers.None);
                Assert.Empty(engine.OnceRequests);
                Assert.Equal("K1FIRST", vm.Logger.Callsign);
                window.KeyPressQwerty(PhysicalKey.Enter, RawInputModifiers.Control);
                window.KeyReleaseQwerty(PhysicalKey.Enter, RawInputModifiers.Control);
                Assert.Equal("K2CARD", Assert.Single(engine.OnceRequests).Qso.WorkedCallsign);
            }
            finally
            {
                window.Close();
            }
        });
    }

    [Fact]
    public async Task CardDoesNotCopyTheDraftDuringALoggerSave()
    {
        var engine = new QsoLoggerEnrichmentTests.FakeEngineClient
        {
            PendingIdentity = new TaskCompletionSource<QsoRipper.Services.GetLogbookIdentityResponse>(),
        };
        using var vm = new MainWindowViewModel(engine, new PendingQsoOperations(engine)) { IsLoggerFocused = true };
        vm.Logger.Callsign = "K1FIRST";
        var save = vm.Logger.LogQsoCommand.ExecuteAsync(null);
        vm.OpenQsoCardCommand.Execute(null);
        Assert.False(vm.IsFullQsoCardOpen);
        vm.Logger.Callsign = "K2NEXT";
        vm.OpenQsoCardCommand.Execute(null);
        var card = Assert.IsType<FullQsoCardViewModel>(vm.FullQsoCard);
        engine.PendingIdentity.SetResult(new QsoRipper.Services.GetLogbookIdentityResponse { LogbookId = engine.LogbookId });
        await save;
        Assert.Same(card, vm.FullQsoCard);
        Assert.Equal("K2NEXT", card.WorkedCallsign);
    }

    [Fact]
    public void StationColumnIsReadOnly()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            if (Application.Current is null)
            {
                AppBuilder.Configure<App>().UseHeadless(new AvaloniaHeadlessPlatformOptions()).SetupWithoutStarting();
            }
            var window = new MainWindow { IsInspectionMode = true };
            var grid = window.FindControl<DataGrid>("RecentQsoGrid")!;
            var station = Assert.Single(grid.Columns, column => Equals(column.Header, "Station"));
            Assert.True(station.IsReadOnly);
            Assert.Contains(grid.Columns, column => Equals(column.Header, "Note") && !column.IsReadOnly);
        });
    }

    [Fact]
    public void StationButtonsUseStationSettingsAndKeepTheCardDraft()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            if (Application.Current is null)
            {
                AppBuilder.Configure<App>().UseHeadless(new AvaloniaHeadlessPlatformOptions()).SetupWithoutStarting();
            }

            using var vm = new MainWindowViewModel(new QsoLoggerEnrichmentTests.FakeEngineClient());
            var requested = 0;
            vm.SettingsRequested += (_, _) => requested++;
            vm.OpenQsoCardCommand.Execute(null);
            var card = Assert.IsType<FullQsoCardViewModel>(vm.FullQsoCard);
            card.Comment = "Unsaved note";
            var view = new FullQsoCardView { DataContext = card };
            var profile = view.FindControl<Button>("OpenStationProfileButton")!;
            Assert.Same(vm.OpenSettingsCommand, profile.Command);
            var host = new Window { Content = view, Width = 1280, Height = 780 };
            try
            {
                host.Show();
                host.Activate();
                Dispatcher.UIThread.RunJobs();
                Assert.True(view.TryHandleNavigationKey(Key.D5, KeyModifiers.Alt));
                Dispatcher.UIThread.RunJobs();
                Assert.True(profile.IsFocused);
                Assert.True(view.FindControl<TextBox>("StationCallsignSnapshotBox")!.IsReadOnly);
            }
            finally
            {
                host.Close();
            }
            profile.Command!.Execute(null);
            Assert.Equal(1, requested);
            Assert.Equal(0, vm.CreateSettingsViewModel().SelectedSectionIndex);
            Assert.Same(card, vm.FullQsoCard);
            Assert.Equal("Unsaved note", card.Comment);
            vm.IsSettingsOpen = true;
            profile.Command.Execute(null);
            Assert.Equal(1, requested);
            var window = new MainWindow { IsInspectionMode = true, DataContext = vm };
            Assert.Same(vm.OpenSettingsCommand, window.FindControl<Button>("ActiveStationButton")!.Command);
        });
    }

    [Fact]
    public void HistoricalStationAndRemoteValuesStayVisibleAndReadOnly()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            if (Application.Current is null)
            {
                AppBuilder.Configure<App>().UseHeadless(new AvaloniaHeadlessPlatformOptions()).SetupWithoutStarting();
            }
            var engine = new QsoLoggerEnrichmentTests.FakeEngineClient();
            using var card = FullQsoCardViewModel.ForEdit(engine, new QsoRecord
            {
                WorkedCallsign = "W1AW",
                StationCallsign = "K7TST",
                StationSnapshot = new StationSnapshot { StationCallsign = "K7TST", Grid = "CN87" },
                LotwSent = true,
                LotwReceived = false,
                QrzLogid = "log-123",
                QrzBookid = "book-456",
            });
            var view = new FullQsoCardView { DataContext = card };
            var host = new Window { Content = view, Width = 1280, Height = 780 };
            try
            {
                host.Show();
                Dispatcher.UIThread.RunJobs();
                Assert.True(FindBox("K7TST").IsReadOnly);
                card.SelectedTabIndex = 2;
                Dispatcher.UIThread.RunJobs();
                Assert.True(FindBox("log-123").IsReadOnly);
                Assert.True(FindBox("book-456").IsReadOnly);
                var sent = FindCheck("LoTW sent");
                var received = FindCheck("LoTW received");
                Assert.True(sent.IsChecked);
                Assert.False(received.IsChecked);
                Assert.False(sent.IsEnabled);
                Assert.False(received.IsEnabled);
                Assert.True(FindCheck("eQSL sent").IsEnabled);
                card.SelectedTabIndex = 4;
                Dispatcher.UIThread.RunJobs();
                Assert.True(FindBox("CN87").IsReadOnly);
            }
            finally
            {
                host.Close();
            }

            TextBox FindBox(string text) =>
                Assert.Single(view.GetVisualDescendants().OfType<TextBox>(), box => box.Text == text && box.IsEffectivelyVisible);

            CheckBox FindCheck(string text) =>
                Assert.Single(view.GetVisualDescendants().OfType<CheckBox>(), box => Equals(box.Content, text) && box.IsEffectivelyVisible);
        });
    }

    [Fact]
    public void UploadReviewInterceptsSaveShortcutAndEscapeKeepsLoggerDraft()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            if (Application.Current is null)
            {
                AppBuilder.Configure<App>().UseHeadless(new AvaloniaHeadlessPlatformOptions()).SetupWithoutStarting();
            }
            var engine = new QsoLoggerEnrichmentTests.FakeEngineClient();
            using var vm = new MainWindowViewModel(engine);
            vm.Logger.Callsign = "K1DRAFT";
            var window = new MainWindow { IsInspectionMode = true, DataContext = vm };
            var review = new UploadReconciliationViewModel(engine) { CloseRequested = () => vm.UploadReview = null };
            vm.UploadReview = review;

            var save = new KeyEventArgs { RoutedEvent = InputElement.KeyDownEvent, Key = Key.Enter, KeyModifiers = KeyModifiers.Control };
            window.RaiseEvent(save);
            Assert.True(save.Handled);
            Assert.Empty(engine.OnceRequests);
            var escape = new KeyEventArgs { RoutedEvent = InputElement.KeyDownEvent, Key = Key.Escape };
            window.RaiseEvent(escape);
            Assert.True(escape.Handled);
            Assert.Null(vm.UploadReview);
            Assert.Equal("K1DRAFT", vm.Logger.Callsign);
        });
    }
}
