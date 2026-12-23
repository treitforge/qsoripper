using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Threading;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Gui.Views;

namespace QsoRipper.Gui.Tests;

public sealed class MainWindowGridTests
{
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
