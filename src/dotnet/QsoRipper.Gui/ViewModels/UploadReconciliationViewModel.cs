using System;
using System.Collections.ObjectModel;
using System.Globalization;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Grpc.Core;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.Utilities;
using QsoRipper.Services;
using QsoRipper.Shared.Formatting;

namespace QsoRipper.Gui.ViewModels;

internal sealed partial class UploadReconciliationViewModel : ObservableObject
{
    private readonly IEngineClient _engine;
    private string? _logbookId;

    internal UploadReconciliationViewModel(IEngineClient engine) => _engine = engine;
    internal Action? CloseRequested { get; set; }

    public ObservableCollection<UploadReconciliationItem> Uploads { get; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasSelection))]
    [NotifyPropertyChangedFor(nameof(CanApply))]
    [NotifyPropertyChangedFor(nameof(NeedsQrzLogId))]
    [NotifyPropertyChangedFor(nameof(NeedsLotwExplanation))]
    private UploadReconciliationItem? _selectedUpload;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanApply))]
    [NotifyPropertyChangedFor(nameof(NeedsQrzLogId))]
    [NotifyPropertyChangedFor(nameof(NeedsLotwExplanation))]
    [NotifyPropertyChangedFor(nameof(MayRetryAutomatically))]
    private int _decisionIndex = -1;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanApply))]
    private string _qrzLogId = string.Empty;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanApply))]
    [NotifyPropertyChangedFor(nameof(CanRefresh))]
    private bool _isBusy;

    [ObservableProperty]
    private string _statusText = string.Empty;

    public bool HasSelection => SelectedUpload is not null;
    public bool NeedsQrzLogId => SelectedUpload?.Provider == RemoteUploadProvider.Qrz && DecisionIndex == 0;
    public bool NeedsLotwExplanation => SelectedUpload?.Provider == RemoteUploadProvider.Lotw && DecisionIndex == 0;
    public bool MayRetryAutomatically => DecisionIndex == 1;
    public bool CanRefresh => !IsBusy;
    public bool CanApply => !IsBusy && SelectedUpload?.IsResolvable == true
        && DecisionIndex is 0 or 1 && (!NeedsQrzLogId || !string.IsNullOrWhiteSpace(QrzLogId));

    [RelayCommand]
    private void Close()
    {
        if (!IsBusy)
        {
            CloseRequested?.Invoke();
        }
    }

    partial void OnSelectedUploadChanged(UploadReconciliationItem? value)
    {
        DecisionIndex = -1;
        QrzLogId = string.Empty;
    }

    [RelayCommand]
    private async Task RefreshAsync()
    {
        if (IsBusy)
        {
            return;
        }
        IsBusy = true;
        try
        {
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(15));
            if (_logbookId is null)
            {
                var identity = await _engine.GetLogbookIdentityAsync(timeout.Token);
                if (string.IsNullOrWhiteSpace(identity.LogbookId))
                {
                    StatusText = "The engine did not identify the logbook.";
                    return;
                }
                _logbookId = identity.LogbookId;
            }
            var response = await _engine.ListUnresolvedUploadsAsync(new ListUnresolvedUploadsRequest { ExpectedLogbookId = _logbookId }, timeout.Token);
            var previous = SelectedUpload?.Attempt;
            var items = response.Uploads.Select(upload => new UploadReconciliationItem(upload)).ToList();
            Uploads.Clear();
            foreach (var item in items)
            {
                Uploads.Add(item);
            }
            SelectedUpload = items.FirstOrDefault(item => previous is not null
                && item.Attempt.LocalId == previous.LocalId && item.Provider == previous.Provider
                && item.Attempt.Revision == previous.Revision) ?? items.FirstOrDefault();
            StatusText = items.Count == 0 ? "No uploads need review." : "Check the remote log before you choose a result.";
        }
        catch (RpcException ex)
        {
            StatusText = ex.StatusCode == StatusCode.Unimplemented
                ? "This engine does not support upload review."
                : "Could not load upload status. The list is unchanged.";
        }
        catch (OperationCanceledException)
        {
            StatusText = "Could not load upload status. The list is unchanged.";
        }
        finally
        {
            IsBusy = false;
        }
    }

    [RelayCommand]
    private async Task ApplyAsync()
    {
        if (!CanApply || _logbookId is null || SelectedUpload is not { } selected)
        {
            return;
        }
        var request = new ResolveUnresolvedUploadRequest
        {
            ExpectedLogbookId = _logbookId,
            LocalId = selected.Attempt.LocalId,
            Provider = selected.Provider,
            ExpectedRevision = selected.Attempt.Revision,
            Action = DecisionIndex == 0 ? UploadReconciliationAction.AlreadyUploaded : UploadReconciliationAction.VerifiedNotUploadedAllowRetry,
        };
        if (NeedsQrzLogId)
        {
            request.QrzLogid = QrzLogId.Trim();
        }
        IsBusy = true;
        try
        {
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(15));
            await _engine.ResolveUnresolvedUploadAsync(request, timeout.Token);
            Uploads.Remove(selected);
            SelectedUpload = Uploads.FirstOrDefault();
            StatusText = "Review saved. No upload was sent.";
        }
        catch (RpcException ex)
        {
            StatusText = ex.StatusCode is StatusCode.Aborted or StatusCode.FailedPrecondition
                ? "This upload changed or is still in progress. Refresh the list."
                : "Could not save the review. The upload remains in the list. Refresh before retrying.";
        }
        catch (OperationCanceledException)
        {
            StatusText = "Could not save the review. The upload remains in the list. Refresh before retrying.";
        }
        finally
        {
            IsBusy = false;
        }
    }
}

internal sealed class UploadReconciliationItem
{
    internal UploadReconciliationItem(UnresolvedUpload upload) => Attempt = upload.Clone();
    internal UnresolvedUpload Attempt { get; }
    internal RemoteUploadProvider Provider => Attempt.Provider;
    public bool IsUnknown => Attempt.State == UnresolvedUploadState.Unknown;
    public bool IsInFlight => Attempt.State == UnresolvedUploadState.InFlight;
    public bool IsResolvable => IsUnknown && Attempt.Provider is RemoteUploadProvider.Qrz or RemoteUploadProvider.Lotw
        && Attempt.AttemptedQso is not null && !string.IsNullOrWhiteSpace(Attempt.LocalId) && !string.IsNullOrWhiteSpace(Attempt.Revision);
    public string Label => $"{ProviderText}  {Attempt.AttemptedQso?.WorkedCallsign ?? "(unknown)"}  -  {(IsUnknown ? "UNKNOWN" : IsInFlight ? "In progress" : "Unavailable")}";
    public string ProviderText => Attempt.Provider switch { RemoteUploadProvider.Qrz => "QRZ", RemoteUploadProvider.Lotw => "LoTW", _ => "Unknown provider" };
    public string AttemptText
    {
        get
        {
            var qso = Attempt.AttemptedQso;
            if (qso is null)
            {
                return "The attempted QSO is not available.";
            }
            var time = qso.UtcTimestamp?.ToDateTimeOffset().ToString("yyyy-MM-dd HH:mm:ss 'UTC'", CultureInfo.InvariantCulture) ?? "Unknown time";
            var attempted = Attempt.AttemptedAt?.ToDateTimeOffset().ToString("yyyy-MM-dd HH:mm:ss 'UTC'", CultureInfo.InvariantCulture) ?? "Unknown time";
            var frequency = qso.FrequencyHz > 0 ? $"{FrequencyFormatter.FormatMhz(qso.FrequencyHz)} MHz" : "Unknown frequency";
            return $"Callsign: {qso.WorkedCallsign}   Station: {qso.StationCallsign}\nQSO time: {time}\nBand: {ProtoEnumDisplay.ForBand(qso.Band)}   Mode: {ProtoEnumDisplay.ForMode(qso.Mode)}   Frequency: {frequency}\nUpload attempt: {attempted}\nGrid: {qso.WorkedGrid}\nComment: {qso.Comment}\nNotes: {qso.Notes}";
        }
    }
}
