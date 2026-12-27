using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Input.Raw;
using Avalonia.Threading;
using Avalonia.VisualTree;
using CommunityToolkit.Mvvm.Input;
using QsoRipper.Domain;
using QsoRipper.Gui.Inspection;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Gui.Views;

namespace QsoRipper.Gui.Tests;

public sealed class MenuMnemonicTests
{
    [Fact]
    public void TrashRestoresOnlyTheSelectedContactAndKeepsTheLoggerDraft()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            EnsureHeadless();
            var client = new UxFixtureEngineClient(new UxCaptureFixture());
            using var vm = new MainWindowViewModel(client);
            var window = new MainWindow { IsInspectionMode = true, DataContext = vm };
            window.Show();
            window.Activate();
            try
            {
                vm.RecentQsos.RefreshCommand.Execute(null);
                Assert.Equal("Trash (0)", window.FindControl<Button>("TrashButton")!.Content);
                int count = vm.RecentQsos.VisibleItemCount;
                Assert.True(count > 1);
                var first = vm.RecentQsos.VisibleItems[0];
                vm.RecentQsos.SelectedQso = first;
                vm.RecentQsos.RequestDeleteSelectedQso();
                vm.RecentQsos.ConfirmDeleteCommand.Execute(null);
                Assert.Equal(count - 1, vm.RecentQsos.VisibleItemCount);
                Assert.Equal("Trash (1)", window.FindControl<Button>("TrashButton")!.Content);
                var logger = window.FindControl<TextBox>("LoggerCallsignBox")!;
                logger.Focus();
                window.KeyTextInput("K1ABC");
                window.KeyPressQwerty(PhysicalKey.T, RawInputModifiers.Control);
                window.KeyReleaseQwerty(PhysicalKey.T, RawInputModifiers.Control);
                Dispatcher.UIThread.RunJobs();
                var trash = Assert.Single(window.OwnedWindows);
                var grid = trash.FindControl<DataGrid>("TrashGrid")!;
                Assert.True(grid.IsReadOnly);
                Assert.Single(grid.ItemsSource.Cast<object>());
                Assert.Equal(0, grid.SelectedIndex);
                trash.KeyPressQwerty(PhysicalKey.R, RawInputModifiers.None);
                trash.KeyReleaseQwerty(PhysicalKey.R, RawInputModifiers.None);
                Dispatcher.UIThread.RunJobs();
                Assert.Empty(grid.ItemsSource.Cast<object>());
                Assert.Equal("Trash (0)", window.FindControl<Button>("TrashButton")!.Content);
                Assert.Equal(count, vm.RecentQsos.VisibleItemCount);
                Assert.Contains(vm.RecentQsos.VisibleItems, item => item.LocalId == first.LocalId);
                trash.KeyPressQwerty(PhysicalKey.Escape, RawInputModifiers.None);
                Dispatcher.UIThread.RunJobs();
                Assert.Empty(window.OwnedWindows);
                Assert.Equal("K1ABC", vm.Logger.Callsign);
            }
            finally
            {
                window.Close();
            }
        });
    }

    [Fact]
    public void FileMenuKeepsMnemonicVisibleAfterReopening()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            EnsureHeadless();
            var window = new MainWindow { IsInspectionMode = true };
            window.Show();
            window.Activate();
            window.FindControl<TextBox>("RecentQsoSearchBox")!.Focus();
            try
            {
                var file = window.FindControl<MenuItem>("FileMenuItem")!;
                var settings = window.FindControl<MenuItem>("SettingsMenuItem")!;
                var activated = false;
                settings.Command = new RelayCommand(() => activated = true);
                for (var i = 0; i < 2; i++)
                {
                    window.KeyPressQwerty(PhysicalKey.AltLeft, RawInputModifiers.Alt);
                    window.KeyPressQwerty(PhysicalKey.F, RawInputModifiers.Alt);
                    window.KeyReleaseQwerty(PhysicalKey.F, RawInputModifiers.Alt);
                    window.KeyReleaseQwerty(PhysicalKey.AltLeft, RawInputModifiers.None);
                    Assert.True(file.IsSubMenuOpen);
                    var text = settings.GetVisualDescendants().OfType<AccessText>().Single();
                    // The platform can clear the window's access-key state after a reopen.
                    window.SetValue(AccessText.ShowAccessKeyProperty, false);
                    Assert.True(text.ShowAccessKey, $"iteration {i}, file {file.Classes.Contains("keyboard-hints")}, settings {settings.Classes.Contains("keyboard-hints")}");
                    window.KeyPressQwerty(PhysicalKey.Escape, RawInputModifiers.None);
                    window.KeyReleaseQwerty(PhysicalKey.Escape, RawInputModifiers.None);
                    Assert.False(file.IsSubMenuOpen);
                }
                window.KeyPressQwerty(PhysicalKey.AltLeft, RawInputModifiers.Alt);
                window.KeyPressQwerty(PhysicalKey.F, RawInputModifiers.Alt);
                window.KeyReleaseQwerty(PhysicalKey.F, RawInputModifiers.Alt);
                window.KeyReleaseQwerty(PhysicalKey.AltLeft, RawInputModifiers.None);
                window.KeyPressQwerty(PhysicalKey.S, RawInputModifiers.None);
                window.KeyReleaseQwerty(PhysicalKey.S, RawInputModifiers.None);
                Assert.True(activated);

                window.MouseDown(new Point(2, window.Bounds.Height - 2), MouseButton.Left);
                window.MouseUp(new Point(2, window.Bounds.Height - 2), MouseButton.Left);
                window.SetValue(AccessText.ShowAccessKeyProperty, false);
                file.IsSubMenuOpen = true;
                Dispatcher.UIThread.RunJobs();
                var pointerText = settings.GetVisualDescendants().OfType<AccessText>().Single();
                Assert.False(pointerText.ShowAccessKey);
            }
            finally
            {
                window.Close();
            }
        });
    }

    [Fact]
    public void ManualLoggerEditsSurviveBandAndModeChanges()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            EnsureHeadless();
            using var vm = new MainWindowViewModel(new MinimalEngineClient());
            var window = new MainWindow { IsInspectionMode = true, DataContext = vm };
            window.Show();
            window.Activate();
            try
            {
                var frequency = window.FindControl<TextBox>("LoggerFrequencyBox")!;
                frequency.Focus();
                frequency.SelectAll();
                window.KeyTextInput("7.031.250");
                vm.Logger.SelectedBandIndex = OperatorOptions.FindBandIndex(Band._40M);
                Assert.Equal("7.031.250", vm.Logger.FrequencyMhz);

                var rst = window.FindControl<TextBox>("LoggerRstSentBox")!;
                rst.Focus();
                rst.SelectAll();
                window.KeyTextInput("579");
                vm.Logger.SelectedModeIndex = OperatorOptions.FindModeIndex(Mode.Cw, null);
                Assert.Equal("579", vm.Logger.RstSent);
                Assert.Equal("599", vm.Logger.RstRcvd);

                var received = window.FindControl<TextBox>("LoggerRstRcvdBox")!;
                received.Focus();
                received.SelectAll();
                window.KeyPressQwerty(PhysicalKey.Delete, RawInputModifiers.None);
                window.KeyReleaseQwerty(PhysicalKey.Delete, RawInputModifiers.None);
                vm.Logger.SelectedModeIndex = OperatorOptions.FindModeIndex(Mode.Ssb, null);
                Assert.Equal("579", vm.Logger.RstSent);
                Assert.Empty(vm.Logger.RstRcvd);
            }
            finally
            {
                window.Close();
            }
        });
    }

    private static void EnsureHeadless()
    {
        if (Application.Current is null)
        {
            AppBuilder.Configure<App>().UseHeadless(new AvaloniaHeadlessPlatformOptions()).SetupWithoutStarting();
        }
    }
}
