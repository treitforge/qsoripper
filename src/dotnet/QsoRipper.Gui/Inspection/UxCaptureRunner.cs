using System;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading.Tasks;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.ApplicationLifetimes;
using Avalonia.Input;
using Avalonia.Media.Imaging;
using Avalonia.Threading;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Gui.Views;
using QsoRipper.Services;

namespace QsoRipper.Gui.Inspection;

internal static class UxCaptureRunner
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        WriteIndented = true
    };

    public static MainWindow CreateWindow(IClassicDesktopStyleApplicationLifetime desktop, UxCaptureOptions options)
    {
        var fixture = UxCaptureFixture.Load(options.FixturePath);
        var portable = options.Scenario is "portable" or "portable-edit" or "portable-visits" or "portable-assign" or "portable-reopen" or "live-spots";
        var engine = new UxFixtureEngineClient(fixture) { Activities = portable ? new UxActivityClient() : null };
        var viewModel = new MainWindowViewModel(engine);
        var window = new MainWindow
        {
            IsInspectionMode = true,
            DataContext = viewModel
        };

        window.Opened += async (_, _) =>
        {
            try
            {
                await viewModel.CheckFirstRunAsync(focusSearch: false);

                using var visits = portable ? await ShowPortableAsync(options, viewModel, engine, window) : null;

                if (string.Equals(options.Scenario, "trash", StringComparison.Ordinal))
                {
                    foreach (var qso in (await engine.ListQsosAsync()).Take(3))
                    {
                        bool linked = qso.WorkedCallsign == "W1AW";
                        if (linked)
                        {
                            qso.QrzLogid = "fixture";
                            await engine.UpdateQsoAsync(qso);
                        }
                        await engine.DeleteQsoAsync(qso.LocalId, linked);
                    }
                    await viewModel.RecentQsos.RefreshAsync();
                    var trash = new TrashWindow { DataContext = viewModel.RecentQsos.Trash };
                    trash.Show(window);
                }

                if (string.Equals(options.Scenario, "pending-qso", StringComparison.Ordinal)
                    || string.Equals(options.Scenario, "rejected-qso", StringComparison.Ordinal))
                {
                    viewModel.Logger.PendingOperations.Pending.Add(new PendingQsoOperation(new LogQsoOnceRequest
                    {
                        OperationId = "af632a2a-b6d8-4e3b-8dd3-3449f76ec4cb",
                        ExpectedLogbookId = "fixture-logbook",
                        Qso = new QsoRecord { WorkedCallsign = "K1TEST" },
                    }, isRejected: string.Equals(options.Scenario, "rejected-qso", StringComparison.Ordinal)));
                }

                if (string.Equals(options.Scenario, "upload-review", StringComparison.Ordinal))
                {
                    var review = new UploadReconciliationViewModel(new UxFixtureEngineClient(fixture));
                    var upload = new UploadReconciliationItem(new UnresolvedUpload
                    {
                        LocalId = "fixture-qso",
                        Provider = RemoteUploadProvider.Qrz,
                        Revision = "fixture-attempt",
                        State = UnresolvedUploadState.Unknown,
                        AttemptedAt = Google.Protobuf.WellKnownTypes.Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 12, 3, 2, 5, 0, TimeSpan.Zero)),
                        AttemptedQso = new QsoRecord
                        {
                            WorkedCallsign = "K1TEST",
                            Band = Band._20M,
                            Mode = Mode.Cw,
                            FrequencyHz = 14225100,
                            UtcTimestamp = Google.Protobuf.WellKnownTypes.Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 12, 3, 2, 0, 0, TimeSpan.Zero)),
                            Comment = "Example contact",
                        },
                    });
                    review.Uploads.Add(upload);
                    review.SelectedUpload = upload;
                    review.DecisionIndex = 0;
                    review.StatusText = "Check the remote log before you choose a result.";
                    viewModel.UploadReview = review;
                }

                if (options.Scenario == "pota-hunter")
                {
                    viewModel.Logger.Callsign = "IW9FFI";
                    viewModel.Logger.FrequencyMhz = "14.250";
                    viewModel.Logger.SelectedModeIndex = OperatorOptions.FindModeIndex(Mode.Ssb, null);
                    var card = FullQsoCardViewModel.ForNew(engine, viewModel.Logger);
                    viewModel.FullQsoCard = card;
                    viewModel.IsFullQsoCardOpen = true;
                    await WaitForRenderAsync();
                    card.SelectedTabIndex = 1;
                    await card.Spot.CheckCommand.ExecuteAsync(null);
                }

                if (string.Equals(options.Scenario, "unverified-grid", StringComparison.Ordinal))
                {
                    var qso = new QsoRecord
                    {
                        LocalId = "fixture-qso",
                        StationCallsign = "K7TST",
                        WorkedCallsign = "W1AW/8",
                        WorkedGrid = "FN31",
                        WorkedGridUnverified = true,
                        Band = Band._20M,
                        Mode = Mode.Cw,
                        UtcTimestamp = Google.Protobuf.WellKnownTypes.Timestamp.FromDateTimeOffset(
                            new DateTimeOffset(2026, 12, 3, 2, 0, 0, TimeSpan.Zero)),
                    };
                    viewModel.FullQsoCard = FullQsoCardViewModel.ForEdit(new UxFixtureEngineClient(fixture), qso);
                    viewModel.IsFullQsoCardOpen = true;
                    await WaitForRenderAsync();
                    viewModel.FullQsoCard.SelectedTabIndex = 1;
                }

                if (!string.IsNullOrWhiteSpace(fixture.SearchText))
                {
                    viewModel.RecentQsos.SearchText = fixture.SearchText;
                }

                if (!string.IsNullOrWhiteSpace(fixture.SelectedLocalId))
                {
                    viewModel.RecentQsos.SelectedQso = viewModel.RecentQsos.VisibleItems
                        .FirstOrDefault(item => string.Equals(item.LocalId, fixture.SelectedLocalId, StringComparison.Ordinal));
                }

                await WaitForRenderAsync();
                await CaptureAsync(window, viewModel, fixture, options);
                desktop.Shutdown(0);
            }
            catch (InvalidOperationException ex)
            {
                Console.Error.WriteLine($"UX capture failed: {ex.Message}");
                desktop.Shutdown(1);
            }
            catch (FileNotFoundException ex)
            {
                Console.Error.WriteLine($"UX capture failed: {ex.Message}");
                desktop.Shutdown(1);
            }
            catch (IOException ex)
            {
                Console.Error.WriteLine($"UX capture failed: {ex.Message}");
                desktop.Shutdown(1);
            }
            catch (JsonException ex)
            {
                Console.Error.WriteLine($"UX capture failed: {ex.Message}");
                desktop.Shutdown(1);
            }
        };

        return window;
    }

    private static async Task<ActivationPanelViewModel?> ShowPortableAsync(
        UxCaptureOptions options, MainWindowViewModel viewModel, UxFixtureEngineClient engine, MainWindow window)
    {
        await viewModel.RefreshActivationAsync();
        if (options.Scenario == "live-spots")
        {
            window.RaiseEvent(new KeyEventArgs
            {
                RoutedEvent = InputElement.KeyDownEvent,
                Key = Key.O,
                KeyModifiers = KeyModifiers.Control,
            });
            await WaitForRenderAsync();
            return null;
        }
        if (options.Scenario == "portable-reopen")
        {
            viewModel.IsInspectorOpen = true;
            await WaitForRenderAsync();
            OpenVisits().Close();
            await WaitForRenderAsync();
            OpenVisits();
            await WaitForRenderAsync();
            return null;

            ActivationWindow OpenVisits()
            {
                window.RaiseEvent(new KeyEventArgs
                {
                    RoutedEvent = InputElement.KeyDownEvent,
                    Key = Key.P,
                    KeyModifiers = KeyModifiers.Control,
                });
                return window.OwnedWindows.OfType<ActivationWindow>().Single(w => w.IsVisible);
            }
        }
        viewModel.Logger.WorkedSites = "US-0001,W7O/CC-001";
        if (options.Scenario is "portable-edit" or "portable-assign")
        {
            var qso = (await engine.ListQsosAsync())[0].Clone();
            qso.PotaRefs.Add("US-0001");
            qso.MySotaRef = "W7O/CC-001";
            viewModel.FullQsoCard = FullQsoCardViewModel.ForEdit(engine, qso);
            viewModel.IsFullQsoCardOpen = true;
        }
        if (options.Scenario is "portable-visits" or "portable-assign")
        {
            var model = viewModel.OpenActivationPanel()!;
            var visits = new ActivationWindow { DataContext = model };
            visits.Show(window);
            model.Query = "Harbor";
            await model.SearchCommand.ExecuteAsync(null);
            model.UseLocalCommand.Execute(null);
            await Task.Delay(300);
            if (options.Scenario == "portable-assign")
            { model.PrepareLinkCommand.Execute("assign"); }
            return model;
        }
        await Task.Delay(300);
        return null;
    }

    private static async Task CaptureAsync(
        MainWindow window,
        MainWindowViewModel viewModel,
        UxCaptureFixture fixture,
        UxCaptureOptions options)
    {
        var target = ResolveTarget(window, options.TargetName);
        Directory.CreateDirectory(Path.GetDirectoryName(options.OutputPath)!);

        var logicalSize = ResolveTargetSize(target);
        if (logicalSize.Width <= 0 || logicalSize.Height <= 0)
        {
            throw new InvalidOperationException($"Capture target '{options.TargetName}' has no rendered size.");
        }

        var pixelSize = new PixelSize(
            Math.Max(1, (int)Math.Ceiling(logicalSize.Width * window.RenderScaling)),
            Math.Max(1, (int)Math.Ceiling(logicalSize.Height * window.RenderScaling)));

        using var bitmap = new RenderTargetBitmap(
            pixelSize,
            new Vector(96 * window.RenderScaling, 96 * window.RenderScaling));
        bitmap.Render(target);
        bitmap.Save(options.OutputPath);

        var summary = new UxCaptureSummary
        {
            Surface = "avalonia",
            Scenario = options.Scenario,
            OutputPath = options.OutputPath,
            FixturePath = options.FixturePath,
            TargetName = options.TargetName,
            ThemeVariant = options.ThemeVariant.ToString(),
            LogicalWidth = logicalSize.Width,
            LogicalHeight = logicalSize.Height,
            PixelWidth = pixelSize.Width,
            PixelHeight = pixelSize.Height,
            RenderScaling = window.RenderScaling,
            RecentQsoCount = viewModel.RecentQsos.VisibleItems.Count,
            SearchText = fixture.SearchText,
            CapturedAtUtc = DateTimeOffset.UtcNow
        };

        var summaryPath = Path.ChangeExtension(options.OutputPath, ".json");
        using (var stream = File.Create(summaryPath))
        {
            JsonSerializer.Serialize(stream, summary, JsonOptions);
        }

        var currentReportPath = Path.Combine(
            Directory.GetCurrentDirectory(),
            "artifacts",
            "ux",
            "current",
            "report.json");
        Directory.CreateDirectory(Path.GetDirectoryName(currentReportPath)!);
        using var reportStream = File.Create(currentReportPath);
        JsonSerializer.Serialize(reportStream, summary, JsonOptions);
    }

    private static async Task WaitForRenderAsync()
    {
        await Dispatcher.UIThread.InvokeAsync(static () => { }, DispatcherPriority.Render);
        await Task.Delay(75);
        await Dispatcher.UIThread.InvokeAsync(static () => { }, DispatcherPriority.Background);
    }

    private static Visual ResolveTarget(MainWindow window, string targetName)
    {
        if (string.Equals(targetName, "LiveSpotWindow", StringComparison.OrdinalIgnoreCase))
        {
            return window.OwnedWindows.OfType<LiveSpotWindow>().Single();
        }
        if (string.Equals(targetName, "ActivationWindow", StringComparison.OrdinalIgnoreCase))
        {
            return window.OwnedWindows.OfType<ActivationWindow>().Single();
        }
        if (string.Equals(targetName, "TrashWindow", StringComparison.OrdinalIgnoreCase))
        {
            return window.OwnedWindows.OfType<TrashWindow>().Single();
        }
        if (string.Equals(targetName, "MainWindow", StringComparison.OrdinalIgnoreCase))
        {
            return window;
        }

        return window.FindControl<Control>(targetName)
            ?? throw new InvalidOperationException($"Could not find capture target '{targetName}' in MainWindow.");
    }

    private static Size ResolveTargetSize(Visual target) =>
        target is Window window
            ? new Size(window.Bounds.Width, window.Bounds.Height)
            : new Size(target.Bounds.Width, target.Bounds.Height);
}

internal sealed class UxCaptureSummary
{
    public string Surface { get; init; } = string.Empty;

    public string Scenario { get; init; } = string.Empty;

    public string OutputPath { get; init; } = string.Empty;

    public string? FixturePath { get; init; }

    public string TargetName { get; init; } = string.Empty;

    public string ThemeVariant { get; init; } = string.Empty;

    public double LogicalWidth { get; init; }

    public double LogicalHeight { get; init; }

    public int PixelWidth { get; init; }

    public int PixelHeight { get; init; }

    public double RenderScaling { get; init; }

    public int RecentQsoCount { get; init; }

    public string SearchText { get; init; } = string.Empty;

    public DateTimeOffset CapturedAtUtc { get; init; }
}
