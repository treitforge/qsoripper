using System.Globalization;
using System.Text.Json;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Cli.Commands;

internal static class ProtectedCreateCommand
{
    public static async Task<int> CreateAsync(GrpcChannel channel, QsoRecord qso)
    {
        try
        {
            var result = await CreateService(channel, PendingCreateJournal.ForCurrentUser()).StartAsync(qso);
            return WriteOutcome(Console.Out, result);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return WriteOutcome(Console.Out, new PendingCreateOutcome("not_sent"));
        }
    }

    public static int List()
    {
        try
        {
            var requests = PendingCreateJournal.ForCurrentUser().Load();
            Console.Write('[');
            for (var i = 0; i < requests.Count; i++)
            {
                if (i != 0)
                { Console.Write(','); }
                var request = requests[i];
                Console.Write("{\"operationId\":");
                WriteString(Console.Out, request.OperationId);
                Console.Write(",\"callsign\":");
                WriteString(Console.Out, request.Qso.WorkedCallsign);
                Console.Write(",\"logbookId\":");
                WriteString(Console.Out, request.ExpectedLogbookId);
                Console.Write('}');
            }
            Console.WriteLine(']');
            return 0;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            Console.Error.WriteLine("Cannot read pending QSOs.");
            return 1;
        }
    }

    public static async Task<int> RetryAsync(GrpcChannel channel, string operationId)
    {
        try
        {
            var result = await CreateService(channel, PendingCreateJournal.ForCurrentUser()).RetryAsync(operationId);
            return WriteOutcome(Console.Out, result);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return WriteOutcome(Console.Out, new PendingCreateOutcome("unavailable"));
        }
    }

    public static async Task<int> GetAsync(string operationId)
    {
        try
        {
            using var output = Console.OpenStandardOutput();
            return await WritePendingAsync(output, PendingCreateJournal.ForCurrentUser(), operationId);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            Console.Error.WriteLine("Cannot read pending QSO.");
            return 1;
        }
    }

    internal static async Task<int> WritePendingAsync(Stream output, PendingCreateJournal journal, string operationId)
    {
        var request = journal.Load().FirstOrDefault(item => string.Equals(item.OperationId, operationId, StringComparison.Ordinal));
        if (request is null)
        { return 1; }
        await StructuredQsoInput.WriteSnapshotAsync(output, request.Qso);
        return 0;
    }

    public static int Acknowledge(string operationId)
    {
        try
        {
            var journal = PendingCreateJournal.ForCurrentUser();
            var request = journal.Load().FirstOrDefault(item => string.Equals(item.OperationId, operationId, StringComparison.Ordinal));
            if (request is null)
            {
                // Another UI instance may already have acknowledged this operation.
                var valid = Guid.TryParseExact(operationId, "D", out var id)
                    && string.Equals(id.ToString("D"), operationId, StringComparison.Ordinal);
                return WriteOutcome(Console.Out, valid
                    ? new PendingCreateOutcome("acknowledged", operationId)
                    : new PendingCreateOutcome("not_found"));
            }
            journal.Remove(request);
            return WriteOutcome(Console.Out, new PendingCreateOutcome("acknowledged", operationId));
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return WriteOutcome(Console.Out, new PendingCreateOutcome("unavailable"));
        }
    }

    internal static int WriteOutcome(TextWriter output, PendingCreateOutcome result)
    {
        output.Write("{\"status\":");
        WriteString(output, result.Status);
        if (result.OperationId is not null)
        { output.Write(",\"operationId\":"); WriteString(output, result.OperationId); }
        if (result.LocalId is not null)
        { output.Write(",\"localId\":"); WriteString(output, result.LocalId); }
        if (result.QsoState != 0)
        { output.Write(",\"qsoState\":"); output.Write(result.QsoState.ToString(CultureInfo.InvariantCulture)); }
        output.WriteLine('}');
        return result.Status is "saved" or "acknowledged" ? 0 : result.Status == "unknown" ? 2 : 1;
    }

    private static void WriteString(TextWriter output, string value)
    {
        output.Write('"');
        output.Write(JsonEncodedText.Encode(value).ToString());
        output.Write('"');
    }

    private static ProtectedCreateService CreateService(GrpcChannel channel, PendingCreateJournal journal)
    {
        var client = new LogbookService.LogbookServiceClient(channel);
        return new ProtectedCreateService(journal,
            async () => (await client.GetLogbookIdentityAsync(new GetLogbookIdentityRequest(), deadline: DateTime.UtcNow.AddSeconds(5))).LogbookId,
            async request => await client.LogQsoOnceAsync(request, deadline: DateTime.UtcNow.AddSeconds(15)));
    }
}
