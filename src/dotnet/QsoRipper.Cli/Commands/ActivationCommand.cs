using System.Globalization;
using Google.Protobuf;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Services;
using QsoRipper.Shared.Portable;

namespace QsoRipper.Cli.Commands;

internal static class ActivationCommand
{
    internal static async Task<int> RunAsync(IActivityClient client, string[] args, bool json, CancellationToken ct)
    {
        try
        {
            switch (args)
            {
                case [] or ["status"]:
                    var active = await client.ActiveAsync(ct);
                    if (json)
                    { JsonOutput.Print(active); }
                    else if (active.Session is null)
                    { Console.WriteLine("No active visit. Use activation start pota <park> or activation start sota <summit>."); }
                    else
                    { PrintSummary(active.Session, active.HasQsoCount ? active.QsoCount : null); }
                    break;
                case ["start", var program, .. var values]:
                    var request = ParseStart(program, values);
                    try
                    {
                        var visit = await client.StartAsync(request, ct);
                        PrintVisit(visit, json);
                    }
                    catch (RpcException ex) when (ex.StatusCode is StatusCode.DeadlineExceeded or StatusCode.Unavailable
                        or StatusCode.Cancelled or StatusCode.Unknown)
                    {
                        Console.Error.WriteLine($"Start result unknown. Retry the same command with --operation-id {request.OperationId}.");
                        throw;
                    }
                    break;
                case ["stop"]:
                    var current = (await client.ActiveAsync(ct)).Session;
                    if (current is null)
                    { Console.WriteLine(json ? "{}" : "No active visit."); }
                    else
                    { PrintVisit(await client.TransitionAsync(current, false, ct), json); }
                    break;
                case ["stop" or "resume", var id]:
                    var target = (await client.GetAsync(SessionId(id), ct)).Session;
                    PrintVisit(await client.TransitionAsync(target, args[0] == "resume", ct), json);
                    break;
                case ["list", .. var paging]:
                    var (offset, limit) = ParsePage(paging);
                    var page = await client.ListAsync(offset, limit, ct);
                    if (json)
                    { JsonOutput.Print(page); }
                    else
                    {
                        foreach (var visit in page.Sessions)
                        {
                            Console.WriteLine($"{visit.SessionId}  {Heading(visit)}  {Time(visit.StartedAt)}  {visit.StationSnapshot?.ActivityLocation?.DisplayName}");
                        }
                        if (page.Sessions.Count == 0)
                        { Console.WriteLine("No activations on this page."); }
                        else if (page.Sessions.Count == limit)
                        { Console.WriteLine($"Next page: activation list --offset {offset + limit} --limit {limit}"); }
                    }
                    break;
                case ["show", var id]:
                    await ShowAsync(client, SessionId(id), json, ct);
                    break;
                case ["assign" or "detach", ..]:
                    var updated = await client.AssignAsync(ParseAssignment(args), ct);
                    if (json)
                    { JsonOutput.Print(updated); }
                    else
                    { Console.WriteLine(updated.HasActivationSessionId ? $"Assigned {updated.LocalId} to {updated.ActivationSessionId}." : $"Detached {updated.LocalId}. Local references retained."); }
                    break;
                case ["export", var id, .. var options]:
                    var file = ParseExport(options);
                    await client.ExportAsync(SessionId(id), file, ct);
                    if (json)
                    { Console.WriteLine("{\"exported\":true}"); }
                    else
                    { Console.WriteLine($"Exported activation {id} to {file}."); }
                    break;
                case ["catalog", "status" or "refresh", var program]:
                    bool refresh = args[1] == "refresh";
                    var status = await client.CatalogAsync(ProgramOf(program), refresh, ct);
                    bool failed = status.HasLastError && !status.Refreshing;
                    if (json)
                    { JsonOutput.Print(status); }
                    else
                    {
                        var state = status.Refreshing ? "updating" : status.LocationCount == 0 ? "empty" : status.Stale ? "stale" : "current";
                        Console.WriteLine($"{Name(status.Program)}  {status.LocationCount} sites  {state}  {Time(status.LastSuccess)}");
                        if (failed)
                        { Console.Error.WriteLine("The last refresh failed. Local references still work."); }
                    }
                    return refresh && failed ? 1 : 0;
                case ["search", var program, .. var terms] when terms.Length > 0:
                    var result = await client.SearchAsync(ProgramOf(program), string.Join(' ', terms), ct);
                    if (json)
                    { JsonOutput.Print(result); }
                    else
                    {
                        foreach (var site in result.Locations)
                        { Console.WriteLine($"{site.Reference}  {site.DisplayName}  {site.Region}  {site.Grid}"); }
                        if (result.Locations.Count == 0)
                        { Console.WriteLine("No matches in the local catalog. You can still enter an exact reference."); }
                    }
                    break;
                default:
                    throw new FormatException("Use activation --help to see available commands.");
            }
            return 0;
        }
        catch (RpcException ex) when (ex.StatusCode is StatusCode.AlreadyExists or StatusCode.Aborted)
        {
            Console.Error.WriteLine("The session, operation ID, or contact conflicts with saved data. Check activation status and activation list before retrying.");
            return 2;
        }
        catch (RpcException ex) when (ex.StatusCode == StatusCode.Unimplemented)
        {
            Console.Error.WriteLine("This engine does not support the requested activation command.");
            return 1;
        }
        catch (Exception ex) when (ex is FormatException or IOException or UnauthorizedAccessException or ArgumentException
            or NotSupportedException or InvalidDataException)
        {
            Console.Error.WriteLine(ex.Message);
            return 1;
        }
    }

    internal static StartActivationRequest ParseStart(string program, string[] args)
    {
        string? operation = null;
        string? notes = null;
        var references = new List<string>();
        for (var i = 0; i < args.Length; i++)
        {
            switch (args[i])
            {
                case "--notes" when i + 1 < args.Length && notes is null:
                    notes = args[++i];
                    break;
                case "--operation-id" when i + 1 < args.Length && operation is null:
                    operation = args[++i];
                    break;
                default:
                    if (args[i].StartsWith('-') || string.IsNullOrWhiteSpace(args[i]))
                    { throw new FormatException("Use activation start <pota|sota> <ref> [refs] [--notes text] [--operation-id uuid]."); }
                    references.Add(args[i]);
                    break;
            }
        }
        return PortableEntry.Start(ProgramOf(program), string.Join(',', references), notes ?? "", operation ?? Guid.NewGuid().ToString("D"));
    }

    private static ActivityProgram ProgramOf(string value) => value.ToUpperInvariant() switch
    {
        "POTA" => ActivityProgram.Pota,
        "SOTA" => ActivityProgram.Sota,
        _ => throw new FormatException("Specify pota or sota."),
    };

    private static string SessionId(string value) => Guid.TryParseExact(value, "D", out var id) && id != Guid.Empty
        ? id.ToString("D") : throw new FormatException("Use a session ID from activation list.");

    private static (uint Offset, uint Limit) ParsePage(string[] args)
    {
        uint? offset = null;
        uint? limit = null;
        for (var i = 0; i < args.Length; i += 2)
        {
            if (i + 1 < args.Length && uint.TryParse(args[i + 1], NumberStyles.None, CultureInfo.InvariantCulture, out var n))
            {
                if (args[i] == "--limit" && limit is null && n is >= 1 and <= 500)
                { limit = n; continue; }
                if (args[i] == "--offset" && offset is null && n <= int.MaxValue)
                { offset = n; continue; }
            }
            throw new FormatException("Use --offset from 0 to 2147483647 and --limit from 1 to 500.");
        }
        return (offset ?? 0, limit ?? 100);
    }

    internal static SetQsoActivationRequest ParseAssignment(string[] args)
    {
        if (args is ["detach", var localId, var previous])
        {
            return new() { LocalId = localId, ExpectedSessionId = SessionId(previous) };
        }
        if (args is not ["assign", var contact, var target, .. var options])
        {
            throw new FormatException("Use activation assign <local-id> <session-id> or activation detach <local-id> <session-id>.");
        }
        var request = new SetQsoActivationRequest { LocalId = contact, SessionId = SessionId(target) };
        for (var i = 0; i < options.Length; i++)
        {
            if (options[i] == "--from" && i + 1 < options.Length && !request.HasExpectedSessionId)
            { request.ExpectedSessionId = SessionId(options[++i]); }
            else if (options[i] == "--replace-local" && !request.ReplaceLocalReferences)
            { request.ReplaceLocalReferences = true; }
            else
            { throw new FormatException("Use --from <previous-session-id> to move a contact. Use --replace-local to correct conflicting local references."); }
        }
        return request;
    }

    internal static string ParseExport(string[] options)
    {
        string? path = null;
        var format = false;
        for (var i = 0; i < options.Length; i += 2)
        {
            if (i + 1 < options.Length && options[i] == "--output" && path is null)
            { path = options[i + 1]; }
            else if (i + 1 < options.Length && options[i] == "--format" && !format && options[i + 1].Equals("adif", StringComparison.OrdinalIgnoreCase))
            { format = true; }
            else
            { throw new FormatException("Use activation export <session-id> [--format adif] --output <file>."); }
        }
        return string.IsNullOrWhiteSpace(path) || path.StartsWith("--", StringComparison.Ordinal)
            ? throw new FormatException("Specify a new file with --output.") : path;
    }

    private static string Name(ActivityProgram program) => program == ActivityProgram.Pota ? "POTA" : "SOTA";

    private static string Heading(ActivationSession session) =>
        $"{(session.Status == ActivationStatus.Active ? "Active" : "Stopped")} {PortableEntry.ProgramLabel(session)} {string.Join(',', session.References)}";

    private static string Time(Google.Protobuf.WellKnownTypes.Timestamp? value) =>
        value?.ToDateTime().ToString("yyyy-MM-dd HH:mm:ss 'UTC'", CultureInfo.InvariantCulture) ?? "-";

    private static void PrintVisit(ActivationSession visit, bool json)
    {
        if (json)
        { JsonOutput.Print(visit); }
        else
        { PrintSummary(visit, null); }
    }

    private static void PrintSummary(ActivationSession visit, ulong? count)
    {
        var station = visit.StationSnapshot;
        Console.WriteLine(Heading(visit));
        Console.WriteLine($"ID: {visit.SessionId}");
        Console.WriteLine($"Station: {station?.StationCallsign}  Operator: {station?.OperatorCallsign}");
        if (station?.ActivityLocation is { } site && site.DisplayName.Length > 0)
        { Console.WriteLine($"Site: {site.DisplayName}  {site.Region}  {site.Grid}"); }
        else
        { Console.WriteLine("No site details in the saved snapshot."); }
        Console.WriteLine($"Start: {Time(visit.StartedAt)}");
        if (visit.EndedAt is not null)
        { Console.WriteLine($"Stop: {Time(visit.EndedAt)}"); }
        if (visit.Notes.Length != 0)
        { Console.WriteLine($"Notes: {visit.Notes}"); }
        if (count.HasValue)
        { Console.WriteLine($"QSOs: {count}"); }
    }

    private static async Task ShowAsync(IActivityClient client, string id, bool json, CancellationToken ct)
    {
        var details = await client.GetAsync(id, ct);
        if (json)
        {
            Console.Write("{\"session\":");
            Console.Write(JsonFormatter.Default.Format(details.Session));
            Console.Write(",\"qsos\":[");
        }
        else
        {
            PrintSummary(details.Session, details.HasQsoCount ? details.QsoCount : null);
            Console.WriteLine("Time UTC                 Callsign      Band   Mode   Worked sites   Local ID");
        }
        var first = true;
        await foreach (var qso in client.MembersAsync(id, ct))
        {
            if (json)
            {
                if (!first)
                { Console.Write(','); }
                Console.Write(JsonFormatter.Default.Format(qso));
            }
            else
            {
                Console.WriteLine($"{Time(qso.UtcTimestamp)}  {qso.WorkedCallsign,-12}  {EnumHelpers.FormatBand(qso.Band),-5}  {EnumHelpers.FormatMode(qso.Mode),-5}  {PortableEntry.Text(qso),-13}  {qso.LocalId}");
            }
            first = false;
        }
        if (json)
        { Console.WriteLine("]}"); }
    }
}
