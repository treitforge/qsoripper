using Grpc.Core;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Services;
using QsoRipper.Shared.Validation;

namespace QsoRipper.Cli.Commands;

// A reference in a saved or imported record is not a request to look up a location.
internal sealed class WorkedSite
{
    private LookupActivityRequest? _selection;

    internal bool TrySelect(string value, QsoRecord qso, out string? error)
    {
        if (_selection is not null)
        {
            error = "Select only one worked site for the grid.";
            return false;
        }
        var reference = value.Trim();
        ActivityProgram program;
        if (ActivitySite.IsPark(reference))
        {
            program = ActivityProgram.Pota;
            reference = reference.ToUpperInvariant();
            if (!qso.PotaRefs.Contains(reference))
            {
                qso.PotaRefs.Add(reference);
            }
        }
        else if (ActivitySite.IsSummit(reference))
        {
            program = ActivityProgram.Sota;
            reference = reference.ToUpperInvariant();
            qso.SotaRef = reference;
        }
        else
        {
            error = "Use a park or summit reference with --worked-site. Examples include US-0001 and W7O/CC-001.";
            return false;
        }
        _selection = new LookupActivityRequest { Program = program, Reference = reference };
        error = null;
        return true;
    }

    internal Task FillGridAsync(GrpcChannel channel, QsoRecord qso) =>
        FillGridAsync(qso, async request =>
        {
            var client = new ActivityCatalogService.ActivityCatalogServiceClient(channel);
            var response = await client.LookupActivityAsync(request, deadline: DateTime.UtcNow.AddSeconds(2));
            return response.Location;
        }, Console.Error);

    internal async Task FillGridAsync(QsoRecord qso, Func<LookupActivityRequest, Task<ActivityLocation?>> lookup, TextWriter errors)
    {
        if (_selection is not { } selected || qso.HasWorkedGrid)
        {
            return;
        }

        // Bind the result to the final callsign, including any --call correction.
        var call = qso.WorkedCallsign;
        ActivityLocation? site;
        try
        {
            site = await lookup(selected);
        }
        catch (RpcException)
        {
            site = null;
        }

        if (!string.Equals(call, qso.WorkedCallsign, StringComparison.Ordinal) || qso.HasWorkedGrid)
        {
            return;
        }
        if (site is not null && site.Program == selected.Program
            && string.Equals(site.Reference, selected.Reference, StringComparison.Ordinal)
            && (site.Program == ActivityProgram.Pota ? qso.PotaRefs.Contains(site.Reference) : qso.SotaRef == site.Reference)
            && MaidenheadGrid.IsValid(site.Grid))
        {
            qso.WorkedGrid = site.Grid.Trim().ToUpperInvariant();
            return;
        }

        errors.WriteLine("No matching grid in the local catalog. Keeping the worked reference and leaving the grid blank.");
    }
}
