using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Input.Raw;
using Avalonia.Threading;
using Avalonia.VisualTree;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Gui.Views;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

internal sealed class IsolatedEngineFactAttribute : FactAttribute
{
    public IsolatedEngineFactAttribute()
    {
        if (string.IsNullOrEmpty(Environment.GetEnvironmentVariable("QSORIPPER_GUI_TEST_ENDPOINT")))
        {
            Skip = "Requires an isolated engine started by the GUI integration harness.";
        }
    }
}

public sealed class IsolatedEngineGuiTests
{
    [IsolatedEngineFact]
    public async Task ManualContactsAndEditRoundTripUseTheLiveEngine()
    {
        var endpoint = Environment.GetEnvironmentVariable("QSORIPPER_GUI_TEST_ENDPOINT")!;
        var configPath = Environment.GetEnvironmentVariable("QSORIPPER_GUI_TEST_CONFIG")!;
        var root = Environment.GetEnvironmentVariable("QSORIPPER_GUI_TEST_ROOT")!;
        var uri = new Uri(endpoint);
        Assert.True(uri.IsLoopback);
        Assert.True(Path.IsPathFullyQualified(root));
        Assert.StartsWith(Path.GetFullPath(root) + Path.DirectorySeparatorChar, Path.GetFullPath(configPath), StringComparison.Ordinal);

        using var channel = GrpcChannel.ForAddress(endpoint);
        var setup = new SetupService.SetupServiceClient(channel);
        var status = (await setup.GetSetupStatusAsync(new GetSetupStatusRequest())).Status;
        var runtime = (await new DeveloperControlService.DeveloperControlServiceClient(channel)
            .GetRuntimeConfigAsync(new GetRuntimeConfigRequest())).Snapshot;
        Assert.Equal(Path.GetFullPath(configPath), Path.GetFullPath(status.ConfigPath));
        Assert.Equal("memory", runtime.ActiveStorageBackend, ignoreCase: true);
        Assert.Equal("K7TST", status.StationProfile.StationCallsign);

        using var client = new EngineGrpcService(channel);
        MainWindow? window = null;
        Window? cardWindow = null;
        MainWindowViewModel? vm = null;
        try
        {
            Dispatcher.UIThread.Invoke(() =>
            {
                if (Application.Current is null)
                {
                    AppBuilder.Configure<App>().UseHeadless(new AvaloniaHeadlessPlatformOptions()).SetupWithoutStarting();
                }
                vm = new MainWindowViewModel(client);
                window = new MainWindow { IsInspectionMode = true, DataContext = vm };
                window.Show();
                window.Activate();
                var band = window.FindControl<Button>("LoggerBandButton")!;
                band.Focus();
                for (var i = 0; i < 2; i++)
                {
                    window.KeyPressQwerty(PhysicalKey.ArrowLeft, RawInputModifiers.None);
                    window.KeyReleaseQwerty(PhysicalKey.ArrowLeft, RawInputModifiers.None);
                }
                var mode = window.FindControl<Button>("LoggerModeButton")!;
                mode.Focus();
                window.KeyPressQwerty(PhysicalKey.ArrowRight, RawInputModifiers.None);
                window.KeyReleaseQwerty(PhysicalKey.ArrowRight, RawInputModifiers.None);
                var frequency = window.FindControl<TextBox>("LoggerFrequencyBox")!;
                frequency.Focus();
                frequency.SelectAll();
                window.KeyTextInput("7.031.250");
                var callsign = window.FindControl<TextBox>("LoggerCallsignBox")!;
                callsign.Focus();
                window.KeyTextInput("W1AAA");
                window.KeyPressQwerty(PhysicalKey.F10, RawInputModifiers.None);
                window.KeyReleaseQwerty(PhysicalKey.F10, RawInputModifiers.None);
            });

            var firstSave = Dispatcher.UIThread.Invoke(() => vm!.Logger.LogQsoCommand.ExecutionTask);
            Assert.NotNull(firstSave);
            await firstSave.WaitAsync(TimeSpan.FromSeconds(15));
            Dispatcher.UIThread.Invoke(() =>
            {
                Assert.Equal(Band._40M, vm!.Logger.SelectedBand.ProtoBand);
                Assert.Equal(Mode.Cw, vm.Logger.SelectedMode.ProtoMode);
                Assert.Equal("7.031.250", vm.Logger.FrequencyMhz);
                Assert.Empty(vm.Logger.Callsign);
                var currentWindow = window!;
                var callsign = currentWindow.FindControl<TextBox>("LoggerCallsignBox")!;
                callsign.Focus();
                currentWindow.KeyTextInput("W1BBB");
                currentWindow.KeyPressQwerty(PhysicalKey.F10, RawInputModifiers.None);
                currentWindow.KeyReleaseQwerty(PhysicalKey.F10, RawInputModifiers.None);
            });
            var secondSave = Dispatcher.UIThread.Invoke(() => vm!.Logger.LogQsoCommand.ExecutionTask);
            Assert.NotNull(secondSave);
            await secondSave.WaitAsync(TimeSpan.FromSeconds(15));

            var records = await client.ListQsosAsync();
            Assert.Equal(2, records.Count);
            Assert.All(records, qso =>
            {
                Assert.Equal(Band._40M, qso.Band);
                Assert.Equal(Mode.Cw, qso.Mode);
                Assert.Equal(7_031_250ul, qso.FrequencyHz);
            });

            var card = Dispatcher.UIThread.Invoke(() => FullQsoCardViewModel.ForEdit(client, records.Single(q => q.WorkedCallsign == "W1AAA")));
            var original = records.Single(q => q.WorkedCallsign == "W1AAA");
            Dispatcher.UIThread.Invoke(() =>
            {
                var cardView = new FullQsoCardView { DataContext = card };
                cardWindow = new Window { Width = 1200, Height = 800, Content = cardView };
                cardWindow.Show();
                cardWindow.Activate();
                Dispatcher.UIThread.RunJobs();
                var comment = cardView.GetVisualDescendants().OfType<TextBox>()
                    .Single(box => box.AcceptsReturn && box.Height == 56);
                comment.Focus();
                cardWindow.KeyTextInput("integration edit");
                cardWindow.KeyPressQwerty(PhysicalKey.Enter, RawInputModifiers.Control);
                cardWindow.KeyReleaseQwerty(PhysicalKey.Enter, RawInputModifiers.Control);
            });
            var save = Dispatcher.UIThread.Invoke(() => card.SaveCommand.ExecutionTask);
            Assert.NotNull(save);
            await save.WaitAsync(TimeSpan.FromSeconds(15));
            var edited = (await client.ListQsosAsync()).Single(q => q.LocalId == original.LocalId);
            Assert.Equal("integration edit", edited.Comment);
            Assert.Equal(original.UtcTimestamp, edited.UtcTimestamp);
            Assert.Equal(original.FrequencyHz, edited.FrequencyHz);
            Assert.Equal(original.Band, edited.Band);
            Assert.Equal(original.Mode, edited.Mode);
        }
        finally
        {
            Dispatcher.UIThread.Invoke(() => { cardWindow?.Close(); window?.Close(); vm?.Dispose(); });
        }
    }
}
