using System.Globalization;
using System.Text;
using System.Text.Json;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Cli.Commands;

internal static class UploadReviewCommand
{
    private static readonly UTF8Encoding StrictUtf8 = new(false, true);

    public static async Task<int> ListAsync(GrpcChannel channel)
    {
        var client = new LogbookService.LogbookServiceClient(channel);
        var identity = await client.GetLogbookIdentityAsync(new GetLogbookIdentityRequest(), deadline: DateTime.UtcNow.AddSeconds(5));
        var response = await client.ListUnresolvedUploadsAsync(
            new ListUnresolvedUploadsRequest { ExpectedLogbookId = identity.LogbookId }, deadline: DateTime.UtcNow.AddSeconds(15));
        await using var output = Console.OpenStandardOutput();
        WriteList(output, identity.LogbookId, response);
        return 0;
    }

    internal static void WriteList(Stream output, string logbookId, ListUnresolvedUploadsResponse response)
    {
        using var writer = new Utf8JsonWriter(output);
        writer.WriteStartArray();
        foreach (var upload in response.Uploads)
        {
            var qso = upload.AttemptedQso;
            writer.WriteStartObject();
            writer.WriteString("logbookId", logbookId);
            writer.WriteString("localId", upload.LocalId);
            writer.WriteString("workedCallsign", qso?.WorkedCallsign ?? "");
            writer.WriteString("utcTimestamp", qso?.UtcTimestamp?.ToDateTime().ToString("O", CultureInfo.InvariantCulture) ?? "");
            writer.WriteString("provider", upload.Provider switch { RemoteUploadProvider.Qrz => "qrz", RemoteUploadProvider.Lotw => "lotw", _ => "unknown" });
            writer.WriteString("state", upload.State switch { UnresolvedUploadState.InFlight => "in_flight", UnresolvedUploadState.Unknown => "unknown", _ => "unspecified" });
            writer.WriteString("revision", upload.Revision);
            writer.WriteString("band", qso is null ? "" : EnumLabel(BandReflection.Descriptor.EnumTypes[0].FindValueByNumber((int)qso.Band)?.Name, "BAND_"));
            writer.WriteString("mode", qso is null ? "" : EnumLabel(ModeReflection.Descriptor.EnumTypes[0].FindValueByNumber((int)qso.Mode)?.Name, "MODE_"));
            if (qso?.HasFrequencyHz == true)
            { writer.WriteNumber("frequencyHz", qso.FrequencyHz); }
            else
            { writer.WriteNull("frequencyHz"); }
            writer.WriteEndObject();
        }
        writer.WriteEndArray();
        writer.Flush();
    }

    private static string EnumLabel(string? name, string prefix) =>
        name?.StartsWith(prefix, StringComparison.Ordinal) == true ? name[prefix.Length..].Replace('_', '.') : name ?? "";

    public static async Task<int> ResolveAsync(GrpcChannel channel, string[] args)
    {
        ResolveUnresolvedUploadRequest request;
        try
        {
            request = ParseRequest(args);
            if (args.Length == 6)
            {
                await using var input = Console.OpenStandardInput();
                request.QrzLogid = await ReadLogIdAsync(input);
            }
        }
        catch (FormatException)
        {
            Console.Error.WriteLine("Invalid upload review request.");
            return 1;
        }

        var client = new LogbookService.LogbookServiceClient(channel);
        await client.ResolveUnresolvedUploadAsync(request, deadline: DateTime.UtcNow.AddSeconds(15));
        Console.WriteLine("{\"status\":\"resolved\"}");
        return 0;
    }

    internal static ResolveUnresolvedUploadRequest ParseRequest(string[] args)
    {
        if (args.Length is not (5 or 6) || args.Take(4).Any(string.IsNullOrEmpty))
        { throw new FormatException(); }
        var provider = args[2] switch { "qrz" => RemoteUploadProvider.Qrz, "lotw" => RemoteUploadProvider.Lotw, _ => throw new FormatException() };
        var action = args[4] switch
        {
            "uploaded" => UploadReconciliationAction.AlreadyUploaded,
            "not-uploaded" => UploadReconciliationAction.VerifiedNotUploadedAllowRetry,
            _ => throw new FormatException(),
        };
        var needsLogId = provider == RemoteUploadProvider.Qrz && action == UploadReconciliationAction.AlreadyUploaded;
        if (needsLogId ? args.Length != 6 || args[5] != "--logid-stdin" : args.Length != 5)
        { throw new FormatException(); }
        return new ResolveUnresolvedUploadRequest
        {
            ExpectedLogbookId = args[0],
            LocalId = args[1],
            Provider = provider,
            ExpectedRevision = args[3],
            Action = action,
        };
    }

    internal static async Task<string> ReadLogIdAsync(Stream input)
    {
        using var buffer = new MemoryStream();
        var chunk = new byte[1024];
        int read;
        while ((read = await input.ReadAsync(chunk)) > 0)
        {
            if (buffer.Length + read > 4120)
            { throw new FormatException(); }
            buffer.Write(chunk, 0, read);
        }
        var data = buffer.ToArray();
        var prefix = "QSU1\n"u8;
        if (!data.AsSpan().StartsWith(prefix))
        { throw new FormatException(); }
        var end = Array.IndexOf(data, (byte)'\n', prefix.Length);
        if (end < 0 || end - prefix.Length is < 1 or > 4)
        { throw new FormatException(); }
        var lengthText = Encoding.ASCII.GetString(data, prefix.Length, end - prefix.Length);
        if (lengthText.Any(static c => c is < '0' or > '9') ||
            !int.TryParse(lengthText, NumberStyles.None, CultureInfo.InvariantCulture, out var length) ||
            length is < 1 or > 4096 || data.Length - end - 1 != length)
        { throw new FormatException(); }
        try
        { return StrictUtf8.GetString(data, end + 1, length); }
        catch (DecoderFallbackException)
        { throw new FormatException(); }
    }
}
