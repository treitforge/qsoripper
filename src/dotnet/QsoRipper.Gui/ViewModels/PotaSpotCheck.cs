using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Grpc.Core;
using QsoRipper.Services;
using QsoRipper.Shared.Formatting;
using QsoRipper.Shared.Portable;
using QsoRipper.Shared.Validation;

namespace QsoRipper.Gui.ViewModels;

internal sealed record SpotDraft(string Call, string Mhz, string Mode, string Sites);

internal sealed partial class PotaSpotCheck(Func<IPotaSpotClient?> client, Func<SpotDraft> read, Action<string> apply)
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
    private async Task CheckAsync(CancellationToken ct)
    {
        var draft = read();
        if (!string.IsNullOrWhiteSpace(draft.Sites))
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
            Status = "POTA spots unavailable.";
            return;
        }
        var revision = _revision;
        Status = "Checking POTA spots...";
        MatchPotaSpotResponse? result = null;
        var failure = "POTA spots unavailable. Enter the park manually.";
        try
        {
            result = await source.MatchSpotAsync(new MatchPotaSpotRequest
            {
                Callsign = draft.Call.Trim(),
                FrequencyHz = hz,
                Mode = draft.Mode.Trim(),
            }, ct);
        }
        catch (RpcException ex) when (ex.StatusCode == StatusCode.FailedPrecondition)
        {
            failure = "POTA spots disabled. Enter the park manually.";
        }
        catch (Exception ex) when (ex is RpcException or InvalidOperationException or OperationCanceledException)
        {
            // Keep provider details out of the UI.
        }
        if (revision != _revision || source != client() || read() != draft || ct.IsCancellationRequested)
        {
            Status = "";
            return;
        }
        if (result?.References.Count == 1 && ActivitySite.IsPark(result.References[0]))
        {
            apply(result.References[0]);
            Status = "POTA spot matched.";
            return;
        }
        Status = result?.References.Count switch
        {
            0 => "No recent POTA spot matches call, frequency and mode.",
            > 1 => "Multiple parks match. Enter the worked sites manually.",
            _ => failure,
        };
    }
}
