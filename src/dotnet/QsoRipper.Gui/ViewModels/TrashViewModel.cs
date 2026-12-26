using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.Utilities;

namespace QsoRipper.Gui.ViewModels;

internal sealed record DeletedQsoItem(
    string LocalId, string Callsign, string Band, string Mode, string ContactUtc, string DeletedUtc, bool PendingRemoteDelete)
{
    public string QrzStatus => PendingRemoteDelete ? "Delete pending" : "No pending delete";

    public static DeletedQsoItem FromQso(QsoRecord qso) => new(
        qso.LocalId, qso.WorkedCallsign, ProtoEnumDisplay.ForBand(qso.Band),
        string.IsNullOrWhiteSpace(qso.Submode) ? ProtoEnumDisplay.ForMode(qso.Mode) : qso.Submode,
        qso.UtcTimestamp?.ToDateTime().ToString("yyyy-MM-dd HH:mm:ss", CultureInfo.InvariantCulture) ?? "-",
        qso.DeletedAt.ToDateTime().ToString("yyyy-MM-dd HH:mm:ss", CultureInfo.InvariantCulture), qso.PendingRemoteDelete);
}

internal sealed partial class TrashViewModel(IEngineClient engine, Func<Task> refreshActive) : ObservableObject
{
    private long _generation;
    private IEngineClient? _loadedFrom;
    private IEngineClient CurrentEngine => engine is SwitchableEngineClient switchable ? switchable.SnapshotClient() : engine;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CountLabel))]
    [NotifyPropertyChangedFor(nameof(Summary))]
    private IReadOnlyList<DeletedQsoItem> _rows = [];

    [ObservableProperty]
    [NotifyCanExecuteChangedFor(nameof(RestoreCommand))]
    private DeletedQsoItem? _selected;

    [ObservableProperty]
    [NotifyCanExecuteChangedFor(nameof(RestoreCommand))]
    [NotifyCanExecuteChangedFor(nameof(RefreshCommand))]
    private bool _isLoading;

    [ObservableProperty]
    [NotifyCanExecuteChangedFor(nameof(RestoreCommand))]
    [NotifyCanExecuteChangedFor(nameof(RefreshCommand))]
    private bool _isRestoring;

    [ObservableProperty]
    private string _message = string.Empty;

    public string CountLabel => _loadedFrom is null ? "Trash" : $"Trash ({Rows.Count:N0})";

    public string Summary
    {
        get
        {
            int pending = Rows.Count(q => q.PendingRemoteDelete);
            return _loadedFrom is null ? "Trash"
                : $"{Rows.Count:N0} in trash   /   {pending:N0} pending QRZ {(pending == 1 ? "delete" : "deletes")}";
        }
    }

    private bool CanRefresh() => !IsRestoring && !IsLoading;

    private bool CanRestore() => CanRefresh() && Selected is { LocalId.Length: > 0 }
        && ReferenceEquals(_loadedFrom, CurrentEngine) && Rows.Contains(Selected);

    [RelayCommand(CanExecute = nameof(CanRefresh))]
    internal async Task RefreshAsync()
    {
        var generation = ++_generation;
        var source = CurrentEngine;
        IsLoading = true;
        Message = "Loading trash...";
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(20));
        try
        {
            var records = await source.ListDeletedQsosAsync(timeout.Token);
            if (generation != _generation || !ReferenceEquals(source, CurrentEngine))
            {
                return;
            }

            var previous = Selected?.LocalId;
            _loadedFrom = source;
            // An empty first result can share the initial empty array.
            OnPropertyChanged(nameof(CountLabel));
            OnPropertyChanged(nameof(Summary));
            Rows = records.Where(q => q.DeletedAt is not null)
                .OrderByDescending(q => q.DeletedAt)
                .Select(DeletedQsoItem.FromQso)
                .ToArray();
            Selected = Rows.FirstOrDefault(q => q.LocalId == previous) ?? (Rows.Count > 0 ? Rows[0] : null);
            Message = Rows.Count == 0 ? "Trash is empty." : string.Empty;
        }
        catch (Exception ex) when (ex is RpcException or OperationCanceledException or InvalidOperationException)
        {
            if (generation == _generation)
            {
                _loadedFrom = null;
                Selected = null;
                Rows = [];
                OnPropertyChanged(nameof(CountLabel));
                OnPropertyChanged(nameof(Summary));
                Message = ex is RpcException { StatusCode: StatusCode.Unimplemented }
                    ? "This engine does not support trash."
                    : "Cannot load trash. Press F5 to retry.";
            }
        }
        finally
        {
            if (generation == _generation)
            {
                IsLoading = false;
            }
        }
    }

    [RelayCommand(CanExecute = nameof(CanRestore))]
    internal async Task RestoreAsync()
    {
        if (!CanRestore() || Selected is not { } target || _loadedFrom is not { } source)
        {
            return;
        }

        IsRestoring = true;
        Message = $"Restoring {target.Callsign}...";
        try
        {
            var response = await source.RestoreQsoAsync(target.LocalId);
            if (!ReferenceEquals(source, CurrentEngine))
            {
                return;
            }

            if (!response.Success)
            {
                Message = "Restore failed. Press F5 to check trash.";
                return;
            }

            if (response.Restored is not { DeletedAt: null, PendingRemoteDelete: false } restored
                || !string.Equals(restored.LocalId, target.LocalId, StringComparison.Ordinal))
            {
                Message = "Could not confirm the restore. Press F5 to check trash.";
                return;
            }

            await Task.WhenAll(RefreshAsync(), refreshActive());
            Selected = null;
            Message = _loadedFrom is null
                ? $"Restored {target.Callsign}. Press F5 to reload trash."
                : $"Restored {target.Callsign}.";
        }
        catch (Exception ex) when (ex is RpcException or OperationCanceledException)
        {
            Message = (ex as RpcException)?.StatusCode switch
            {
                StatusCode.Unimplemented => "This engine does not support restore.",
                StatusCode.FailedPrecondition or StatusCode.Aborted => "The QSO is busy or has changed. Press F5 to check trash.",
                _ => "Could not confirm the restore. Press F5 to check trash."
            };
        }
        finally
        {
            IsRestoring = false;
        }
    }
}
