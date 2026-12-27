using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Input.Raw;
using Avalonia.Threading;
using Avalonia.VisualTree;
using Google.Protobuf.WellKnownTypes;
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
        // Windows known folders ignore the temporary environment of the test process.
        var localData = IsolatedDirectory(OperatingSystem.IsWindows() ? "LOCALAPPDATA" : "XDG_DATA_HOME", root);
        _ = IsolatedDirectory(OperatingSystem.IsWindows() ? "APPDATA" : "XDG_CONFIG_HOME", root);
        var pendingDirectory = Path.Combine(localData, "pending-gui-qsos");

        using var channel = GrpcChannel.ForAddress(endpoint);
        var setup = new SetupService.SetupServiceClient(channel);
        var status = (await setup.GetSetupStatusAsync(new GetSetupStatusRequest())).Status;
        var runtime = (await new DeveloperControlService.DeveloperControlServiceClient(channel)
            .GetRuntimeConfigAsync(new GetRuntimeConfigRequest())).Snapshot;
        Assert.Equal(Path.GetFullPath(configPath), Path.GetFullPath(status.ConfigPath));
        Assert.Equal("memory", runtime.ActiveStorageBackend, ignoreCase: true);
        Assert.Equal("K7TST", status.StationProfile.StationCallsign);

        using var client = new EngineGrpcService(channel);
        using var otherChannel = GrpcChannel.ForAddress(endpoint);
        using var otherClient = new EngineGrpcService(otherChannel);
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
                vm = new MainWindowViewModel(client, new PendingQsoOperations(client, pendingDirectory));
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

            Assert.True(Directory.Exists(pendingDirectory));
            Assert.Empty(Directory.EnumerateFiles(pendingDirectory));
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

            // Use a second client to change the same field while the card is open.
            edited.ExtraFields["APP_TEST"] = " original\nvalue=1 ";
            Assert.True((await client.UpdateQsoAsync(edited)).Success);
            var conflictBase = (await client.ListQsosAsync()).Single(q => q.LocalId == original.LocalId);
            var reviewedConflict = false;
            var presenterEntered = false;
            string? presenterFailure = null;
            var conflictCard = Dispatcher.UIThread.Invoke(() =>
            {
                var next = FullQsoCardViewModel.ForEdit(client, conflictBase);
                next.ConflictPresenter = (baseQso, draft, conflict) =>
                {
                    presenterEntered = true;
                    try
                    {
                        var conflictVm = new QsoConflictResolutionViewModel(baseQso, draft, conflict);
                        var dialog = new QsoConflictResolutionWindow(conflictVm);
                        var result = dialog.ShowDialog<QsoConflictResolutionResult?>(cardWindow!);
                        Dispatcher.UIThread.RunJobs();
                        Assert.Contains("integration edit", conflictVm.Groups[0].OriginalText, StringComparison.Ordinal);
                        Assert.Contains("other client", conflictVm.Groups[0].CurrentText, StringComparison.Ordinal);
                        Assert.Contains("my edit", conflictVm.Groups[0].DraftText, StringComparison.Ordinal);
                        var apply = dialog.FindControl<Button>("ApplyChoicesButton")!;
                        Assert.False(apply.IsEnabled);
                        var choices = dialog.GetVisualDescendants().OfType<ComboBox>().Single();
                        choices.Focus();
                        dialog.KeyPressQwerty(PhysicalKey.ArrowDown, RawInputModifiers.None);
                        dialog.KeyReleaseQwerty(PhysicalKey.ArrowDown, RawInputModifiers.None);
                        dialog.KeyPressQwerty(PhysicalKey.Enter, RawInputModifiers.None);
                        dialog.KeyReleaseQwerty(PhysicalKey.Enter, RawInputModifiers.None);
                        Dispatcher.UIThread.RunJobs();
                        Assert.True(apply.IsEnabled);
                        apply.Focus();
                        dialog.KeyPressQwerty(PhysicalKey.Enter, RawInputModifiers.None);
                        reviewedConflict = true;
                        return result;
                    }
                    catch (Exception ex)
                    {
                        presenterFailure = ex.ToString();
                        throw;
                    }
                };
                var nextView = new FullQsoCardView { DataContext = next };
                cardWindow!.Content = nextView;
                cardWindow.Activate();
                Dispatcher.UIThread.RunJobs();
                var comment = nextView.GetVisualDescendants().OfType<TextBox>()
                    .Single(box => box.AcceptsReturn && box.Height == 56);
                comment.Focus();
                comment.SelectAll();
                cardWindow.KeyTextInput("my edit");
                return next;
            });
            var otherClientQso = conflictBase.Clone();
            otherClientQso.Comment = "other client's edit";
            otherClientQso.Notes = "other client's note";
            Assert.True((await otherClient.UpdateQsoAsync(otherClientQso)).Success);
            var conflictingDraft = conflictBase.Clone();
            conflictingDraft.Comment = "my edit";
            var observedConflict = await client.MergeQsoUpdateAsync(conflictBase, conflictingDraft);
            Assert.NotNull(observedConflict.Conflict);
            Dispatcher.UIThread.Invoke(() =>
            {
                var activeWindow = cardWindow!;
                activeWindow.KeyPressQwerty(PhysicalKey.Enter, RawInputModifiers.Control);
                activeWindow.KeyReleaseQwerty(PhysicalKey.Enter, RawInputModifiers.Control);
            });
            var conflictSave = Dispatcher.UIThread.Invoke(() => conflictCard.SaveCommand.ExecutionTask);
            Assert.NotNull(conflictSave);
            await conflictSave.WaitAsync(TimeSpan.FromSeconds(15));
            Assert.True(reviewedConflict, $"Conflict dialog was not shown. Card status: {conflictCard.StatusText}; presenter entered: {presenterEntered}; presenter failure: {presenterFailure}");
            var resolved = (await client.ListQsosAsync()).Single(q => q.LocalId == original.LocalId);
            Assert.Equal("my edit", resolved.Comment);
            Assert.Equal("other client's note", resolved.Notes);
            Assert.Equal(" original\nvalue=1 ", resolved.ExtraFields["APP_TEST"]);
            Assert.Equal(original.UtcTimestamp, resolved.UtcTimestamp);
            Assert.Equal(original.FrequencyHz, resolved.FrequencyHz);

            Assert.True((await client.DeleteQsoAsync(original.LocalId)).Success);
            Assert.DoesNotContain(await client.ListQsosAsync(), qso => qso.LocalId == original.LocalId);
            var trash = vm!.RecentQsos.Trash;
            await Dispatcher.UIThread.InvokeAsync(trash.RefreshAsync);
            var deleted = Assert.Single(trash.Rows);
            Assert.Equal(original.LocalId, deleted.LocalId);
            Assert.False(deleted.PendingRemoteDelete);
            Assert.NotEqual("-", deleted.DeletedUtc);
            await Dispatcher.UIThread.InvokeAsync(trash.RestoreAsync);
            Assert.Empty(trash.Rows);
            Assert.Empty(await client.ListDeletedQsosAsync());
            var restored = (await client.ListQsosAsync()).Single(qso => qso.LocalId == original.LocalId);
            Assert.Null(restored.DeletedAt);
            Assert.Equal(resolved.ExtraFields, restored.ExtraFields);
            Assert.Equal(resolved.Comment, restored.Comment);
            Assert.Contains(vm.RecentQsos.VisibleItems, row => row.LocalId == original.LocalId);
            await VerifyHistoricalCommentEditAsync(vm, client);
            await VerifyStationChangesAsync(vm, client, restored);
        }
        finally
        {
            Dispatcher.UIThread.Invoke(() => { cardWindow?.Close(); window?.Close(); vm?.Dispose(); });
        }
    }

    private static async Task VerifyHistoricalCommentEditAsync(MainWindowViewModel vm, EngineGrpcService client)
    {
        var record = new QsoRecord
        {
            StationCallsign = "K7TST",
            WorkedCallsign = "W1HIS",
            UtcTimestamp = Timestamp.FromDateTime(new DateTime(2024, 12, 31, 23, 59, 37, DateTimeKind.Utc)),
            UtcEndTimestamp = Timestamp.FromDateTime(new DateTime(2025, 1, 1, 0, 0, 17, DateTimeKind.Utc)),
            FrequencyHz = 14_074_123,
            Band = Band._20M,
            Mode = Mode.Mfsk,
            Submode = "FT4",
            RstSent = new RstReport { Raw = "-12" },
            RstReceived = new RstReport { Readability = 5, Strength = 7, Tone = 9 },
            Notes = "  first line\n" + new string('N', 2048) + "  ",
        };
        record.ExtraFields["APP_TEST"] = "  a=b\nSECOND=two\n  ";
        await client.LogQsoAsync(record);
        var original = Assert.Single(await client.ListQsosAsync(), qso => qso.WorkedCallsign == record.WorkedCallsign);
        Assert.Equal(record.Notes, original.Notes);
        Assert.Equal(record.RstReceived, original.RstReceived);
        Assert.Equal(record.ExtraFields, original.ExtraFields);
        await Dispatcher.UIThread.InvokeAsync(async () =>
        {
            await vm.RecentQsos.RefreshAsync();
            vm.RecentQsos.SelectedQso = Assert.Single(vm.RecentQsos.VisibleItems, row => row.LocalId == original.LocalId);
            vm.IsLoggerFocused = false;
            vm.OpenQsoCardCommand.Execute(null);
            var card = Assert.IsType<FullQsoCardViewModel>(vm.FullQsoCard);
            Assert.True(card.IsEditingExisting);
            card.Comment = "Worked after midnight";
            await card.SaveCommand.ExecuteAsync(null);
            Assert.False(vm.IsFullQsoCardOpen, card.StatusText);
        });
        var edited = Assert.Single(await client.ListQsosAsync(), qso => qso.LocalId == original.LocalId);
        var expected = original.Clone();
        expected.Comment = "Worked after midnight";
        expected.UpdatedAt = edited.UpdatedAt;
        Assert.Equal(expected, edited);
    }

    private static async Task VerifyStationChangesAsync(MainWindowViewModel vm, EngineGrpcService client, QsoRecord original)
    {
        Assert.Equal("K7TST", original.StationCallsign);
        Assert.Equal("CN87", original.StationSnapshot.Grid);
        AssertNoRemoteLinks(original);

        await Dispatcher.UIThread.InvokeAsync(async () =>
        {
            await vm.CheckFirstRunAsync();
            vm.IsLoggerFocused = true;
            vm.OpenQsoCardCommand.Execute(null);
            var draft = Assert.IsType<FullQsoCardViewModel>(vm.FullQsoCard);
            Assert.Equal("K7TST", draft.SnapshotStationCallsign);
            draft.WorkedCallsign = "W1CCC";
            draft.Comment = "New station";
            await ChangeStationAsync(vm, "K7NEW", "CN85");
            Assert.Same(draft, vm.FullQsoCard);
            Assert.Equal("K7NEW", draft.StationCallsign);
            Assert.Equal("CN85", draft.SnapshotGrid);
            Assert.Equal("New station", draft.Comment);
            await draft.SaveCommand.ExecuteAsync(null);
            Assert.False(vm.IsFullQsoCardOpen, draft.StatusText);
        });

        var records = await client.ListQsosAsync();
        Assert.Contains(records, qso => qso.LocalId == original.LocalId);
        var added = Assert.Single(records, qso => qso.WorkedCallsign == "W1CCC");
        Assert.Equal("K7NEW", added.StationCallsign);
        Assert.Equal("K7NEW", added.StationSnapshot.StationCallsign);
        Assert.Equal("CN85", added.StationSnapshot.Grid);
        AssertNoRemoteLinks(added);

        await Dispatcher.UIThread.InvokeAsync(async () =>
        {
            await vm.RecentQsos.RefreshAsync();
            vm.RecentQsos.SelectedQso = Assert.Single(vm.RecentQsos.VisibleItems, row => row.LocalId == original.LocalId);
            vm.IsLoggerFocused = false;
            vm.OpenQsoCardCommand.Execute(null);
            var edit = Assert.IsType<FullQsoCardViewModel>(vm.FullQsoCard);
            Assert.True(edit.IsEditingExisting);
            Assert.Same(vm.OpenSettingsCommand, edit.OpenStationProfileCommand);
            edit.Comment = "Historical edit";
            await ChangeStationAsync(vm, "K7NEXT", "CN86");
            Assert.Equal(original.StationCallsign, edit.StationCallsign);
            Assert.Equal(original.StationSnapshot.Grid, edit.SnapshotGrid);
            await edit.SaveCommand.ExecuteAsync(null);
            Assert.False(vm.IsFullQsoCardOpen, edit.StatusText);
        });

        var edited = Assert.Single(await client.ListQsosAsync(), qso => qso.LocalId == original.LocalId);
        Assert.Equal("Historical edit", edited.Comment);
        Assert.Equal(original.StationCallsign, edited.StationCallsign);
        Assert.Equal(original.StationSnapshot, edited.StationSnapshot);
        AssertNoRemoteLinks(edited);
    }

    private static async Task ChangeStationAsync(MainWindowViewModel vm, string callsign, string grid)
    {
        var settings = vm.CreateSettingsViewModel();
        await settings.LoadAsync();
        Assert.Equal(0, settings.SelectedSectionIndex);
        settings.Callsign = callsign;
        settings.GridSquare = grid;
        await settings.SaveCommand.ExecuteAsync(null);
        Assert.True(settings.DidSave, settings.ErrorMessage);
        await vm.OnSettingsClosedAsync(settings.DidSave);
        Assert.Equal(callsign, vm.StationCallsign);
    }

    private static void AssertNoRemoteLinks(QsoRecord qso)
    {
        Assert.False(qso.HasLotwSent);
        Assert.False(qso.HasLotwReceived);
        Assert.False(qso.HasQrzLogid);
        Assert.False(qso.HasQrzBookid);
    }

    private static string IsolatedDirectory(string variable, string root)
    {
        var path = Environment.GetEnvironmentVariable(variable);
        Assert.False(string.IsNullOrEmpty(path));
        Assert.True(Path.IsPathFullyQualified(path));
        Assert.StartsWith(Path.GetFullPath(root) + Path.DirectorySeparatorChar, Path.GetFullPath(path), StringComparison.Ordinal);
        Assert.True(Directory.Exists(path));
        return path;
    }
}
