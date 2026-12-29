using CommunityToolkit.Mvvm.ComponentModel;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Shared.Portable;

namespace QsoRipper.Gui.ViewModels;

/// <summary>Validate on the keystroke. Resolve the primary site from the local catalog after typing stops.</summary>
internal sealed partial class SiteHint : ObservableObject
{
    private int _sequence;

    [ObservableProperty]
    private string _description = "";

    [ObservableProperty]
    private bool _invalid;

    internal void Update(string text, IEngineClient engine) => UpdateCore(text, engine, null, null);

    internal void UpdateVisit(string text, IActivityClient client, ActivityProgram program) =>
        UpdateCore(text, null, client, program);

    private void UpdateCore(string text, IEngineClient? engine, IActivityClient? client, ActivityProgram? expected)
    {
        var sequence = ++_sequence;
        if (PortableEntry.TryParse(text, out var parks, out var summit, out var error)
            && expected.HasValue && !string.IsNullOrWhiteSpace(text))
        {
            error = PortableEntry.VisitError(expected.Value, parks.Count, summit is not null);
        }
        Invalid = error is not null;
        Description = error ?? "";
        if (Invalid || string.IsNullOrWhiteSpace(text))
        {
            return;
        }
        var program = expected ?? (parks.Count > 0 ? ActivityProgram.Pota : ActivityProgram.Sota);
        var primary = program == ActivityProgram.Pota ? parks[0] : summit!;
        var count = parks.Count + (summit is null ? 0 : 1);
        _ = DescribeAsync(engine, client, program, primary, count, sequence);
    }

    private async Task DescribeAsync(IEngineClient? engine, IActivityClient? client, ActivityProgram program, string reference, int count, int sequence)
    {
        await Task.Delay(220);
        if (_sequence != sequence)
        {
            return;
        }
        try
        {
            client ??= engine?.Activities;
            var match = client is null ? null : await client.LookupAsync(program, reference, CancellationToken.None);
            if (_sequence == sequence && (engine is null || engine.Activities == client))
            {
                Description = match is null ? "Reference only. No local match."
                    : $"{match.DisplayName}  {match.Grid}" + (count > 1 ? $"  +{count - 1}" : "");
            }
        }
        catch (Exception ex) when (ex is RpcException or InvalidOperationException or OperationCanceledException)
        {
            if (_sequence == sequence)
            { Description = "Catalog unavailable. Exact references still work."; }
        }
    }
}
