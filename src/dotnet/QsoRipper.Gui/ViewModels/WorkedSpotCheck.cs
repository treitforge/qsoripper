using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Grpc.Core;
using QsoRipper.Services;
using QsoRipper.Shared.Formatting;
using QsoRipper.Shared.Portable;
using QsoRipper.Shared.Validation;

namespace QsoRipper.Gui.ViewModels;

internal sealed record SpotDraft(string Call, string Mhz, string Mode, string Sites);

internal sealed partial class WorkedSpotCheck(Func<ISpotClient?> client, Func<SpotDraft> read, Action<string> apply)
    : ObservableObject
{
    private int _revision;

    [ObservableProperty]
    private string _status = "";

    internal void Reset()
    {
        _revision++;
        Status = "";
    }

    [RelayCommand]
    private Task CheckAsync(CancellationToken ct) => MatchAsync(false, ct);

    [RelayCommand]
    private Task CheckSotaAsync(CancellationToken ct) => MatchAsync(true, ct);

    private async Task MatchAsync(bool summit, CancellationToken ct)
    {
        var revision = ++_revision;
        var program = summit ? "SOTA" : "POTA";
        var draft = read();
        if (!PortableEntry.TryParse(draft.Sites, out var parks, out var peak, out _) ||
            (summit ? peak != null : parks.Count != 0))
        {
            Status = "Clear the worked site first.";
            return;
        }
        if (string.IsNullOrWhiteSpace(draft.Call) || string.IsNullOrWhiteSpace(draft.Mode) ||
            !FrequencyFormatter.TryParseMhzToHz(draft.Mhz, out var hz) || hz > 300_000_000_000)
        {
            Status = "Enter a callsign, mode and frequency in MHz.";
            return;
        }
        var source = client();
        if (source is null)
        {
            Status = $"{program} spots unavailable.";
            return;
        }
        Status = $"Checking {program} spots...";
        Google.Protobuf.Collections.RepeatedField<string>? result = null;
        var failure = $"{program} spots unavailable. Enter the site manually.";
        try
        {
            result = summit
                ? (await source.MatchSummitAsync(new MatchSotaSpotRequest
                {
                    Callsign = draft.Call.Trim(),
                    FrequencyHz = hz,
                    Mode = draft.Mode.Trim(),
                }, ct)).References
                : (await source.MatchSpotAsync(new MatchPotaSpotRequest
                {
                    Callsign = draft.Call.Trim(),
                    FrequencyHz = hz,
                    Mode = draft.Mode.Trim(),
                }, ct)).References;
        }
        catch (RpcException ex) when (ex.StatusCode == StatusCode.FailedPrecondition)
        {
            failure = $"{program} spots disabled. Enter the site manually.";
        }
        catch (Exception ex) when (ex is RpcException or InvalidOperationException or OperationCanceledException)
        {
            // Keep provider details out of the UI.
        }
        if (revision != _revision)
        {
            return;
        }
        if (source != client() || read() != draft || ct.IsCancellationRequested)
        {
            Status = "";
            return;
        }
        if (result is [var site] && (summit ? ActivitySite.IsSummit(site) : ActivitySite.IsPark(site)))
        {
            // Preserve the other program when a station operates from a park and a summit.
            apply(string.IsNullOrWhiteSpace(draft.Sites) ? site : $"{draft.Sites},{site}");
            Status = $"{program} spot matched.";
            return;
        }
        Status = result?.Count switch
        {
            0 => $"No recent {program} spot matches call, frequency and mode.",
            > 1 => "Multiple sites match. Enter the worked site manually.",
            _ => failure,
        };
    }
}
