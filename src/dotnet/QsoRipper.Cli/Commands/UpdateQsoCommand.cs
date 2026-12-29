using System.Globalization;
using System.Text.Json;
using Google.Protobuf;
using Google.Protobuf.Reflection;
using Grpc.Core;
using Grpc.Net.Client;
using QsoRipper.Cli;
using QsoRipper.Domain;
using QsoRipper.Services;
using QsoRipper.Shared.Formatting;
using QsoRipper.Shared.Validation;

namespace QsoRipper.Cli.Commands;

internal static class UpdateQsoCommand
{
    public static async Task<int> RunAsync(GrpcChannel channel, string localId, string[] args)
    {
        if (args.Length == 0 || CliCommandMetadata.HasHelpArgument("update", args))
        {
            Console.WriteLine(CliHelpText.GetCommandHelp("update"));
            return args.Length == 0 ? 1 : 0;
        }

        var client = new LogbookService.LogbookServiceClient(channel);
        if (args[0] == "--edit-stdin-v1")
        {
            return await RunProtectedAsync(channel, client, localId, args[1..]);
        }

        var getResponse = await client.GetQsoAsync(
            new GetQsoRequest { LocalId = localId }, deadline: DateTime.UtcNow.AddSeconds(5));
        if (getResponse.Qso is not { } baseline)
        {
            Console.Error.WriteLine($"QSO not found: {localId}");
            return 1;
        }

        var enrich = false;
        var qso = baseline.Clone();

        var site = new WorkedSite();
        if (!TryApplyUpdates(args, qso, ref enrich, out var error, baseline, site))
        {
            Console.Error.WriteLine(error);
            return 1;
        }

        await site.FillGridAsync(channel, qso);
        return await SubmitAsync(channel, client, new MergeQsoUpdateRequest { BaseQso = baseline, Qso = qso },
            enrich, structured: false);
    }

    private static int ReportUpdate(string localId, MergeQsoUpdateResponse response)
    {
        if (response.Conflict is not null)
        {
            Console.Error.WriteLine("Another client changed this QSO. Review the current record before you retry the update.");
            return 2;
        }
        if (response.Qso is not { } qso || !string.Equals(qso.LocalId, localId, StringComparison.Ordinal))
        {
            Console.Error.WriteLine("The engine did not return the updated QSO.");
            return 1;
        }

        Console.WriteLine($"Updated QSO: {localId}");
        Console.WriteLine($"  {qso.WorkedCallsign} on {EnumHelpers.FormatBand(qso.Band)} {EnumHelpers.FormatMode(qso.Mode)}");

        if (qso.HasWorkedGrid)
        {
            Console.WriteLine($"  Grid: {qso.WorkedGrid}");
        }

        if (qso.HasWorkedCountry)
        {
            Console.WriteLine($"  Country: {qso.WorkedCountry}");
        }

        if (response.HasSyncError)
        {
            Console.WriteLine($"  QRZ sync: {response.SyncError}");
        }

        return 0;
    }

    private static async Task<int> RunProtectedAsync(GrpcChannel channel, LogbookService.LogbookServiceClient client,
        string localId, string[] args)
    {
        StructuredQsoInput input;
        try
        {
            using var stdin = Console.OpenStandardInput();
            input = await StructuredQsoInput.ReadAsync(stdin, requireBase: true);
        }
        catch (FormatException ex)
        {
            Console.Error.WriteLine(ex.Message);
            return 1;
        }
        var site = new WorkedSite();
        if (!TryBuildProtectedUpdate(localId, args, input, out var request, out var enrich, out var error, site))
        {
            Console.Error.WriteLine(error);
            return 1;
        }
        await site.FillGridAsync(channel, request!.Qso);
        return await SubmitAsync(channel, client, request, enrich, structured: true);
    }

    private static async Task<int> SubmitAsync(GrpcChannel channel, LogbookService.LogbookServiceClient client,
        MergeQsoUpdateRequest request, bool enrich, bool structured)
    {
        if (enrich)
        {
            await LogQsoCommand.EnrichFromLookup(channel, request.Qso);
        }
        try
        {
            var response = await client.MergeQsoUpdateAsync(request, deadline: DateTime.UtcNow.AddSeconds(15));
            return structured
                ? ReportProtectedResult(request.BaseQso.LocalId, response, Console.Out, Console.Error, request.BaseQso, request.Qso)
                : ReportUpdate(request.BaseQso.LocalId, response);
        }
        catch (RpcException ex) when (ex.StatusCode == StatusCode.Aborted)
        {
            Console.Error.WriteLine("The QSO could not be saved because it changed. Try again.");
            return 2;
        }
        catch (RpcException ex) when (ex.StatusCode is StatusCode.DeadlineExceeded or StatusCode.Unavailable)
        {
            Console.Error.WriteLine("QSO update UNKNOWN. Check the current QSO before you retry.");
            return 1;
        }
        catch (RpcException ex) when (ex.StatusCode == StatusCode.Unimplemented)
        {
            Console.Error.WriteLine("The engine does not support protected QSO edits.");
            return 1;
        }
    }

    internal static int ReportProtectedResult(string localId, MergeQsoUpdateResponse response, TextWriter output, TextWriter errors,
        QsoRecord? baseline = null, QsoRecord? draft = null)
    {
        if (response.Conflict is { } conflict)
        {
            if (baseline is null || draft is null || conflict.CurrentQso is null ||
                !string.Equals(localId, conflict.CurrentQso.LocalId, StringComparison.Ordinal))
            {
                errors.WriteLine("The engine returned invalid conflict information.");
                return 1;
            }
            output.Write("{\"conflict\":");
            output.Write(JsonFormatter.Default.Format(conflict));
            output.Write(",\"display\":[");
            for (var i = 0; i < conflict.Groups.Count; i++)
            {
                if (i != 0)
                { output.Write(','); }
                var group = conflict.Groups[i];
                output.Write("{\"label\":");
                WriteJsonString(output, string.Join(", ", group.FieldPaths.Concat(group.ExtraFieldKeys.Select(static key => $"Extra: {key}"))));
                output.Write(",\"original\":");
                WriteJsonString(output, FormatConflictGroup(group, baseline));
                output.Write(",\"current\":");
                WriteJsonString(output, FormatConflictGroup(group, conflict.CurrentQso));
                output.Write(",\"draft\":");
                WriteJsonString(output, FormatConflictGroup(group, draft));
                output.Write('}');
            }
            output.WriteLine("]}");
            errors.WriteLine("The QSO changed in another client. Resolve the conflict before saving.");
            return 2;
        }
        if (response.Qso is null)
        {
            errors.WriteLine("The engine did not return the updated QSO.");
            return 1;
        }
        output.WriteLine($"Updated QSO: {localId}");
        return 0;
    }

    private static void WriteJsonString(TextWriter output, string text)
    {
        output.Write('"');
        output.Write(JsonEncodedText.Encode(text).ToString());
        output.Write('"');
    }

    private static string FormatConflictGroup(QsoMergeConflictGroup group, QsoRecord qso)
    {
        var lines = new List<string>();
        foreach (var path in group.FieldPaths)
        {
            FieldDescriptor? field = QsoRecord.Descriptor.FindFieldByName(path);
            var value = field is null || field.IsMap || field.IsRepeated ? "(unavailable)"
                : field.HasPresence && !field.Accessor.HasValue(qso) ? "(not set)"
                : FormatConflictValue(field.Accessor.GetValue(qso));
            lines.Add($"{path}: {value}");
        }
        foreach (var key in group.ExtraFieldKeys)
        {
            var value = qso.ExtraFields.TryGetValue(key, out var text)
                ? $"\"{JsonEncodedText.Encode(text)}\"" : "(not set)";
            lines.Add($"{key}: {value}");
        }
        return string.Join("\n", lines);
    }

    private static string FormatConflictValue(object value) => value switch
    {
        string text => $"\"{JsonEncodedText.Encode(text)}\"",
        IMessage message => JsonFormatter.Default.Format(message),
        IFormattable formatted => formatted.ToString(null, CultureInfo.InvariantCulture),
        _ => value.ToString() ?? string.Empty,
    };

    internal static bool TryBuildProtectedUpdate(string localId, string[] args, StructuredQsoInput input,
        out MergeQsoUpdateRequest? request, out bool enrich, out string? error, WorkedSite? site = null)
    {
        request = null;
        enrich = false;
        if (input.BaseQso is not { } baseline || !string.Equals(localId, baseline.LocalId, StringComparison.Ordinal))
        {
            error = "The QSO edit baseline does not match the selected record.";
            return false;
        }
        var desired = baseline.Clone();
        if (!TryApplyUpdates(args, desired, ref enrich, out error, baseline, site))
        { return false; }
        if (input.ReplaceExtraFields)
        {
            desired.ExtraFields.Clear();
            foreach (var field in input.ExtraFields)
            { desired.ExtraFields.Add(field.Key, field.Value); }
        }
        request = new MergeQsoUpdateRequest { BaseQso = baseline.Clone(), Qso = desired };
        if (input.ReviewedConflict is { } conflict)
        {
            if (conflict.CurrentQso is null || !string.Equals(localId, conflict.CurrentQso.LocalId, StringComparison.Ordinal) ||
                input.Choices is null || input.Choices.Count != conflict.Groups.Count || conflict.Groups.Count == 0)
            {
                error = "The conflict information does not match the selected record.";
                request = null;
                return false;
            }
            request.ResolutionCurrent = conflict.CurrentQso.Clone();
            for (var i = 0; i < conflict.Groups.Count; i++)
            {
                request.Resolutions.Add(new QsoMergeResolution { Group = conflict.Groups[i].Clone(), Choice = input.Choices[i] });
            }
        }
        return true;
    }

    internal static bool TryApplyUpdates(string[] args, QsoRecord qso, ref bool enrich, out string? error, QsoRecord? previous = null,
        WorkedSite? site = null)
    {
        previous ??= qso.Clone();
        var explicitSubmode = false;
        error = null;

        for (var i = 0; i < args.Length; i++)
        {
            switch (args[i])
            {
                case "--call" when i < args.Length - 1:
                    qso.WorkedCallsign = args[++i].ToUpperInvariant();
                    break;
                case "--call":
                    error = "Missing value for --call.";
                    return false;
                case "--pota-ref" or "--sota-ref" or "--my-pota-ref" or "--my-sota-ref":
                    var option = args[i];
                    if (!(site ??= new WorkedSite()).TryReference(option, ++i < args.Length ? args[i] : null, qso, out error))
                    {
                        return false;
                    }
                    break;
                case "--worked-site":
                    if (!(site ??= new WorkedSite()).TrySelect(++i < args.Length ? args[i] : "", qso, out error))
                    {
                        return false;
                    }
                    break;
                case "--grid" when i < args.Length - 1:
                    qso.WorkedGrid = args[++i].ToUpperInvariant();
                    break;
                case "--grid":
                    error = "Missing value for --grid.";
                    return false;
                case "--country" when i < args.Length - 1:
                    qso.WorkedCountry = args[++i];
                    break;
                case "--country":
                    error = "Missing value for --country.";
                    return false;
                case "--cq-zone" when i < args.Length - 1:
                    var zone = args[++i];
                    if (zone.Length == 0)
                    {
                        qso.ClearWorkedCqZone();
                    }
                    else if (LogQsoCommand.TryParseCqZone(zone, out var cqZone))
                    {
                        qso.WorkedCqZone = cqZone;
                    }
                    else
                    {
                        error = "Invalid CQ zone. Use a number from 1 through 40.";
                        return false;
                    }

                    break;
                case "--cq-zone":
                    error = "Missing value for --cq-zone.";
                    return false;
                case "--state" when i < args.Length - 1:
                    qso.WorkedState = args[++i].ToUpperInvariant();
                    break;
                case "--state":
                    error = "Missing value for --state.";
                    return false;
                case "--freq" when i < args.Length - 1:
                    var freqValue = args[++i];
                    if (!FrequencyFormatter.TryParseMhzToHz(freqValue, out var hz))
                    {
                        error = $"Invalid value for --freq: {freqValue}. Use MHz such as 14.074 or 14.074.123.";
                        return false;
                    }

                    {
                        qso.FrequencyHz = hz;
#pragma warning disable CS0612
                        qso.FrequencyKhz = FrequencyFormatter.RoundToKhz(hz);
#pragma warning restore CS0612
                    }

                    break;
                case "--freq":
                    error = "Missing value for --freq.";
                    return false;
                case "--comment" when i < args.Length - 1:
                    qso.Comment = args[++i];
                    break;
                case "--comment":
                    error = "Missing value for --comment.";
                    return false;
                case "--band" when i < args.Length - 1:
                    try
                    {
                        qso.Band = EnumHelpers.ParseBand(args[++i]);
                    }
                    catch (ArgumentException ex)
                    {
                        error = ex.Message;
                        return false;
                    }

                    break;
                case "--band":
                    error = "Missing value for --band.";
                    return false;
                case "--mode" when i < args.Length - 1:
                    try
                    {
                        qso.Mode = EnumHelpers.ParseMode(args[++i]);
                    }
                    catch (ArgumentException ex)
                    {
                        error = ex.Message;
                        return false;
                    }

                    break;
                case "--mode":
                    error = "Missing value for --mode.";
                    return false;
                case "--rst-sent" when i < args.Length - 1:
                    if (!LogQsoCommand.TryParseRst(args[++i], out var rstSent))
                    {
                        error = $"Invalid value for --rst-sent: {args[i]}. Use 2 or 3 digits or a signed digital report.";
                        return false;
                    }

                    qso.RstSent = rstSent;
                    break;
                case "--rst-sent":
                    error = "Missing value for --rst-sent.";
                    return false;
                case "--rst-rcvd" when i < args.Length - 1:
                    if (!LogQsoCommand.TryParseRst(args[++i], out var rstReceived))
                    {
                        error = $"Invalid value for --rst-rcvd: {args[i]}. Use 2 or 3 digits or a signed digital report.";
                        return false;
                    }

                    qso.RstReceived = rstReceived;
                    break;
                case "--rst-rcvd":
                    error = "Missing value for --rst-rcvd.";
                    return false;
                case "--at" when i < args.Length - 1:
                    var ts = TimeParser.Parse(args[++i]);
                    if (ts is null)
                    {
                        error = "Invalid --at value. Use relative (30.minutes, 2.hours) or absolute (2026-04-12T19:30:00Z).";
                        return false;
                    }

                    qso.UtcTimestamp = ts;
                    break;
                case "--at":
                    error = "Missing value for --at.";
                    return false;
                case "--enrich":
                    enrich = true;
                    break;
                case "--notes" when i < args.Length - 1:
                    qso.Notes = args[++i];
                    break;
                case "--notes":
                    error = "Missing value for --notes.";
                    return false;
                case "--name" when i < args.Length - 1:
                    qso.WorkedOperatorName = args[++i];
                    break;
                case "--name":
                    error = "Missing value for --name.";
                    return false;
                case "--time-off" when i < args.Length - 1:
                    var endTs = TimeParser.Parse(args[++i]);
                    if (endTs is null)
                    {
                        error = "Invalid --time-off value.";
                        return false;
                    }
                    qso.UtcEndTimestamp = endTs;
                    break;
                case "--time-off":
                    error = "Missing value for --time-off.";
                    return false;
                case "--tx-power" when i < args.Length - 1:
                    qso.TxPower = args[++i];
                    break;
                case "--tx-power":
                    error = "Missing value for --tx-power.";
                    return false;
                case "--submode" when i < args.Length - 1:
                    explicitSubmode = true;
                    qso.Submode = args[++i];
                    break;
                case "--submode":
                    error = "Missing value for --submode.";
                    return false;
                case "--contest-id" when i < args.Length - 1:
                    qso.ContestId = args[++i];
                    break;
                case "--contest-id":
                    error = "Missing value for --contest-id.";
                    return false;
                case "--serial-sent" when i < args.Length - 1:
                    qso.SerialSent = args[++i];
                    break;
                case "--serial-sent":
                    error = "Missing value for --serial-sent.";
                    return false;
                case "--serial-rcvd" when i < args.Length - 1:
                    qso.SerialReceived = args[++i];
                    break;
                case "--serial-rcvd":
                    error = "Missing value for --serial-rcvd.";
                    return false;
                case "--exchange-sent" when i < args.Length - 1:
                    qso.ExchangeSent = args[++i];
                    break;
                case "--exchange-sent":
                    error = "Missing value for --exchange-sent.";
                    return false;
                case "--exchange-rcvd" when i < args.Length - 1:
                    qso.ExchangeReceived = args[++i];
                    break;
                case "--exchange-rcvd":
                    error = "Missing value for --exchange-rcvd.";
                    return false;
                case "--prop-mode" when i < args.Length - 1:
                    qso.PropMode = args[++i];
                    break;
                case "--prop-mode":
                    error = "Missing value for --prop-mode.";
                    return false;
                case "--sat-name" when i < args.Length - 1:
                    qso.SatName = args[++i];
                    break;
                case "--sat-name":
                    error = "Missing value for --sat-name.";
                    return false;
                case "--sat-mode" when i < args.Length - 1:
                    qso.SatMode = args[++i];
                    break;
                case "--sat-mode":
                    error = "Missing value for --sat-mode.";
                    return false;
                case "--iota" when i < args.Length - 1:
                    qso.WorkedIota = args[++i];
                    break;
                case "--iota":
                    error = "Missing value for --iota.";
                    return false;
                case "--arrl-section" when i < args.Length - 1:
                    qso.WorkedArrlSection = args[++i];
                    break;
                case "--arrl-section":
                    error = "Missing value for --arrl-section.";
                    return false;
                case "--worked-county" when i < args.Length - 1:
                    qso.WorkedCounty = args[++i];
                    break;
                case "--worked-county":
                    error = "Missing value for --worked-county.";
                    return false;
                case "--skcc" when i < args.Length - 1:
                    qso.Skcc = args[++i];
                    break;
                case "--skcc":
                    error = "Missing value for --skcc.";
                    return false;
                default:
                    error = $"Unknown option: {args[i]}";
                    return false;
            }
        }

        if (qso.Mode != previous.Mode && !explicitSubmode)
        {
            qso.ClearSubmode();
        }
        error = ContactValidation.GetError(qso, previous);
        return error is null;
    }
}
