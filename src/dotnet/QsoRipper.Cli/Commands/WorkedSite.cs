using Grpc.Core;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Services;
using QsoRipper.Shared.Portable;
using QsoRipper.Shared.Validation;

namespace QsoRipper.Cli.Commands;

// A reference in a saved or imported record is not a request to look up a location.
internal sealed class WorkedSite
{
    private LookupActivityRequest? _selection;
    private readonly HashSet<string> _supplied = new(StringComparer.Ordinal);

    internal bool TryReference(string option, string? value, QsoRecord qso, out string? error)
    {
        var local = option is "--my-pota-ref" or "--my-sota-ref";
        var pota = option is "--my-pota-ref" or "--pota-ref";
        error = $"Specify {(pota ? "one or more parks" : "one summit")} with {option}.";
        if (value is null || !PortableEntry.TryParse(value, out var parks, out var summit, out _))
        {
            return false;
        }
        if (pota)
        {
            if (summit is not null || (parks.Count == 0 && value.Length != 0))
            {
                return false;
            }
            var target = local ? qso.MyPotaRefs : qso.PotaRefs;
            if (_supplied.Add(option))
            {
                target.Clear();
            }
            else if (parks.Count == 0 || target.Count == 0)
            {
                return false;
            }
            foreach (var park in parks)
            {
                if (!target.Contains(park))
                {
                    target.Add(park);
                }
            }
            if (!local && _selection is { Program: ActivityProgram.Pota } selected && !target.Contains(selected.Reference))
            {
                target.Add(selected.Reference);
            }
        }
        else
        {
            if (parks.Count > 0 || (summit is null && value.Length != 0) || !_supplied.Add(option)
                || (!local && _selection is { Program: ActivityProgram.Sota } selected && selected.Reference != summit))
            {
                return false;
            }
            if (local)
            {
                if (summit is null)
                { qso.ClearMySotaRef(); }
                else
                { qso.MySotaRef = summit; }
            }
            else if (summit is null)
            { qso.ClearSotaRef(); }
            else
            { qso.SotaRef = summit; }
        }
        error = null;
        return true;
    }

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
            if (_supplied.Contains("--sota-ref") && qso.SotaRef != reference)
            {
                error = "Select the same summit for --sota-ref and --worked-site.";
                return false;
            }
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
