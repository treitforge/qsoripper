using CommunityToolkit.Mvvm.ComponentModel;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Gui.Utilities;
using QsoRipper.Services;
using QsoRipper.Shared.Formatting;
using QsoRipper.Shared.Portable;

namespace QsoRipper.Gui.ViewModels;

internal sealed partial class LiveSpotPanelViewModel(
    ISpotClient client, QsoLoggerViewModel logger, FullQsoCardViewModel? card = null) : ObservableObject, IDisposable
{
    private readonly CancellationTokenSource _lifetime = new();
    private CancellationTokenSource? _selection;
    private GetSpotContextResponse? _context;
    private bool _disposed;
    private string _tuneResult = "";

    [ObservableProperty] private IReadOnlyList<LiveSpotRow> _rows = [];
    [ObservableProperty] private LiveSpotRow? _selected;
    [ObservableProperty] private string _feedStatus = "Reading POTA and SOTA spots...";
    [ObservableProperty] private string _notice = "";
    [ObservableProperty] private string _detail = "";
    [ObservableProperty] private string _pairLabel = "";
    [ObservableProperty] private bool _includeCompanion;
    [ObservableProperty] private bool _canPair;
    [ObservableProperty] private bool _canTune;
    [ObservableProperty] private bool _canPrepare;
    [ObservableProperty] private bool _busy;
    internal bool Prepared { get; private set; }
    internal Task SelectionTask { get; private set; } = Task.CompletedTask;

    internal async Task RefreshAsync()
    {
        if (Busy || _disposed)
        {
            return;
        }
        var previous = Selected;
        Busy = true;
        Selected = null;
        Notice = "Reading spots...";
        try
        {
            var result = await client.GetSpotsAsync(_lifetime.Token);
            if (_disposed)
            {
                return;
            }
            FeedStatus = string.Join("     ", result.Feeds
                .Where(f => f.Source is SpotSource.Pota or SpotSource.Sota)
                .Select(f => $"{ProtoEnumDisplay.ForSpotSource(f.Source)} {ProtoEnumDisplay.ForSpotStatus(f.Status)}"));
            Rows = result.Spots.Select(s => new LiveSpotRow(s)).ToArray();
            Busy = false;
            Selected = previous is not null ? Rows.FirstOrDefault(previous.SameReport) : Rows.Count > 0 ? Rows[0] : null;
            if (Selected is null)
            {
                Notice = Rows.Count == 0 ? "No spots. Check the engine feeds and press F5." : "The report changed. Select a spot.";
            }
        }
        catch (Exception e) when (e is RpcException or InvalidOperationException or OperationCanceledException)
        {
            Rows = [];
            FeedStatus = "Spots unavailable";
            Notice = "Press F5 to try again or Esc to log manually.";
        }
        finally
        {
            Busy = false;
        }
    }

    partial void OnSelectedChanged(LiveSpotRow? value)
    {
        _selection?.Cancel();
        _selection?.Dispose();
        _selection = null;
        _context = null;
        CanPair = IncludeCompanion = CanPrepare = CanTune = false;
        PairLabel = Detail = Notice = _tuneResult = "";
        if (value is null || _disposed)
        {
            return;
        }

        Notice = "Checking this report and QSO history...";
        _selection = CancellationTokenSource.CreateLinkedTokenSource(_lifetime.Token);
        SelectionTask = CheckAsync(value, _selection.Token);
    }

    private async Task CheckAsync(LiveSpotRow row, CancellationToken ct)
    {
        GetSpotContextResponse? result = null;
        try
        {
            result = await client.GetSpotContextAsync(row.Report, ct);
        }
        catch (Exception e) when (e is RpcException or InvalidOperationException or OperationCanceledException)
        {
            // A failed context check disables tuning, but the operator can still prepare the fields.
        }
        if (ct.IsCancellationRequested)
        {
            return;
        }
        _context = result;
        CanPrepare = row.Report.Band != Band.Unspecified && (card is not null || row.BandIndex >= 0);
        Notice = !CanPrepare ? "Unsupported band. Check the frequency and enter it manually." : "";
        UpdateState();
    }

    internal void UpdateAge()
    {
        foreach (var row in Rows)
        {
            row.UpdateAge();
        }
        UpdateState();
    }

    private void UpdateState()
    {
        if (Selected is not { } row || _disposed || Busy)
        {
            return;
        }
        var current = _context?.Current == true && !row.Stale;
        CanTune = current && _context?.TuningEnabled == true && row.Report.Band != Band.Unspecified;
        CanPair = current && _context?.Companion is { } companion && !row.Expired(companion);
        if (!CanPair && IncludeCompanion)
        {
            IncludeCompanion = false;
            Notice = "The matching report expired. Press F5 to refresh.";
        }
        PairLabel = CanPair ? $"Also include {string.Join(", ", _context!.Companion.References)}   (Space)" : "";
        var tune = CanTune ? (_context!.RadioMode.Length == 0 ? "Tune frequency only." : $"Tune with {_context.RadioMode}.")
            : "Tune unavailable.";
        Detail = Join(Review(row), tune);
    }

    private static string Join(params string[] parts) => string.Join(" ", parts.Where(p => p.Length != 0));

    private string Review(LiveSpotRow row) => Join(
        row.Stale || _context?.Current == false ? "Stale or changed spot." : "",
        row.ModeHint,
        _context switch
        {
            null => "History unavailable.",
            { PossibleDuplicate: true, WorkedThisVisit: true } => "Possible duplicate this visit.",
            { PossibleDuplicate: true } => "Possible duplicate today.",
            { WorkedThisVisit: true } => "Worked this visit.",
            { WorkedBefore: true } => "Worked before.",
            _ => "No prior QSO.",
        });

    internal async Task TuneAsync()
    {
        if (Busy || _disposed || Selected is not { } row)
        {
            return;
        }
        UpdateState();
        if (!CanTune)
        {
            return;
        }
        Busy = true;
        CanPrepare = CanTune = false;
        Notice = "Tuning...";
        try
        {
            var result = await client.TuneSpotAsync(row.Report, _lifetime.Token);
            var mode = result.RadioMode.Length == 0 ? "Frequency only. Check the mode." : result.RadioMode;
            _tuneResult = $"Tuned {FrequencyFormatter.FormatMhz(result.FrequencyHz)} MHz. {mode}";
        }
        catch (Exception e) when (e is RpcException or InvalidOperationException or OperationCanceledException)
        {
            _tuneResult = "Tune failed. Check the radio. Manual logging is available.";
        }
        finally
        {
            Busy = false;
        }
        if (!_disposed && ReferenceEquals(row, Selected))
        {
            Notice = _tuneResult;
            CanPrepare = card is not null || row.BandIndex >= 0;
            UpdateState();
        }
    }

    internal bool Prepare()
    {
        if (_disposed || Busy || !CanPrepare || Selected is not { } row)
        {
            return false;
        }
        var pair = IncludeCompanion;
        UpdateState();
        if (pair && !CanPair)
        {
            return false;
        }
        if (row.WorkedSites(pair ? _context?.Companion : null) is not { } sites)
        {
            Notice = "Check the references and enter them manually.";
            return false;
        }
        var status = Join(Review(row), _tuneResult);
        Prepared = card?.PrepareSpot(row, sites, status) ?? logger.PrepareSpot(row, sites, status);
        if (!Prepared)
        {
            Notice = "Finish or clear the current contact before you prepare a new one.";
        }
        return Prepared;
    }

    public void Dispose()
    {
        _disposed = true;
        _lifetime.Cancel();
        _selection?.Dispose();
        _lifetime.Dispose();
    }
}
