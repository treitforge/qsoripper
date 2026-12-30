using CommunityToolkit.Mvvm.ComponentModel;
using Grpc.Core;
using QsoRipper.Services;
using QsoRipper.Shared.Portable;

namespace QsoRipper.Gui.ViewModels;

internal sealed partial class MainWindowViewModel
{
    private const string ActivationShortcut = "POTA / SOTA   Ctrl+P";
    private GetActiveActivationResponse? _activeVisit;
    private IActivityClient? _visitEngine;
    private DateTime _nextVisitCheck;
    private int _visitCheck;
    private bool _endVisitChecks;

    [ObservableProperty] private string _activationLabel = ActivationShortcut;
    [ObservableProperty] private string _activationTip = "Start or inspect a portable visit (Ctrl+P).";

    internal event EventHandler? ActivationsRequested;

    private void OnActivationsRequested(object? sender, EventArgs e) => ActivationsRequested?.Invoke(this, e);

    internal ActivationPanelViewModel? OpenActivationPanel() =>
        _engine.Activities is { } client ? new(client, Logger, FullQsoCard) : null;

    internal LiveSpotPanelViewModel? OpenLiveSpots() =>
        _engine.Activities is { } client ? new(client, Logger, FullQsoCard) : null;

    private void UpdateVisitClock()
    {
        var now = DateTime.UtcNow;
        if (_activeVisit?.Session is { } active)
        {
            ActivationLabel = ActivationPanelViewModel.Summary(active, _activeVisit.HasQsoCount ? _activeVisit.QsoCount : null, now, compact: true);
        }
        if (!IsWizardOpen && !IsEngineSwitching && !IsEngineUnreachable && now >= _nextVisitCheck)
        { _ = RefreshActivationAsync(); }
    }

    internal async Task RefreshActivationAsync(bool refreshLocation = false)
    {
        if (_endVisitChecks)
        { return; }
        _nextVisitCheck = DateTime.UtcNow.AddSeconds(10);
        var check = ++_visitCheck;
        try
        {
            var client = _engine.Activities;
            if (_visitEngine != client)
            {
                _activeVisit = null;
                _visitEngine = client;
                ActivationLabel = ActivationShortcut;
                refreshLocation = true;
            }
            if (client is null)
            { return; }
            var response = await client.ActiveAsync(CancellationToken.None);
            if (_endVisitChecks || check != _visitCheck || client != _engine.Activities)
            { return; }
            // Keep the location pending until the same check has read both values.
            // An unknown visit after a disconnect can also mean the operator returned home.
            if (refreshLocation || _activeVisit is null || response.Session?.SessionId != _activeVisit.Session?.SessionId)
            {
                _activeVisit = null;
                using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
                var context = (await _engine.GetActiveStationContextAsync(timeout.Token)).Context;
                if (_endVisitChecks || check != _visitCheck || client != _engine.Activities)
                { return; }
                _activeStationProfile = context?.EffectiveActiveProfile?.Clone();
                FullQsoCard?.RefreshStationPreview(_activeStationProfile);
            }
            _activeVisit = response;
            ActivationLabel = ActivationShortcut;
            ActivationTip = "Start or inspect a portable visit (Ctrl+P).";
            if (response.Session is { } active)
            {
                ActivationLabel = ActivationPanelViewModel.Summary(active, response.HasQsoCount ? response.QsoCount : null, DateTime.UtcNow, compact: true);
                ActivationTip = $"{ActivationPanelViewModel.Heading(active)}\n{ActivationPanelViewModel.Location(active)}\nCtrl+P  Manage visits";
            }
        }
        catch (Exception ex) when (ex is RpcException or InvalidOperationException or OperationCanceledException)
        {
            if (_endVisitChecks || check != _visitCheck)
            { return; }
            _activeVisit = null;
            ActivationLabel = "POTA / SOTA   Unknown";
            ActivationTip = "Activation status unavailable. Press Ctrl+P to retry.";
            if (ex is RpcException { StatusCode: StatusCode.Unimplemented })
            { _nextVisitCheck = DateTime.UtcNow.AddMinutes(5); }
        }
    }
}
