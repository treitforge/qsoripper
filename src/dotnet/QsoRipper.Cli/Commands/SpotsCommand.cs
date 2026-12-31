using System.Globalization;
using Google.Protobuf;
using Grpc.Core;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Cli.Commands;

internal static class SpotsCommand
{
    internal static (SpotFilter Filter, bool Follow) Parse(string[] args)
    {
        var filter = new SpotFilter();
        bool follow = false;
        int i = 0;
        if (args.Length > 0 && !args[0].StartsWith('-'))
        {
            switch (args[i++])
            {
                case "all":
                    break;
                case "dx":
                    filter.Sources.Add(SpotSource.DxCluster);
                    filter.Sources.Add(SpotSource.DxWeb);
                    break;
                case "pota":
                    filter.Sources.Add(SpotSource.Pota);
                    break;
                case "sota":
                    filter.Sources.Add(SpotSource.Sota);
                    break;
                default:
                    throw new FormatException("Select all, dx, pota, sota, or status.");
            }
        }
        while (i < args.Length)
        {
            var option = args[i++];
            if (option == "--follow")
            {
                follow = true;
                continue;
            }
            if (i == args.Length || args[i].StartsWith('-'))
            {
                throw new FormatException("Specify a value after each filter.");
            }
            string value = args[i++];
            switch (option)
            {
                case "--band":
                    filter.Band = EnumHelpers.ParseBand(value);
                    break;
                case "--mode":
                    filter.Mode = value.ToUpperInvariant();
                    break;
                case "--call":
                    filter.CallsignPattern = value.ToUpperInvariant();
                    break;
                case "--max-age":
                    filter.MaxAgeSeconds = Number(value, 3600);
                    break;
                case "--limit":
                    filter.Limit = Number(value, 1000);
                    break;
                default:
                    throw new FormatException("Unknown filter. See spots --help.");
            }
        }
        return (filter, follow);
    }

    private static uint Number(string text, uint max) => uint.TryParse(text, NumberStyles.None, CultureInfo.InvariantCulture, out uint n)
        && n > 0 && n <= max ? n : throw new FormatException($"Use an integer from 1 to {max}.");

    private static string Source(SpotSource source) => source switch
    {
        SpotSource.Pota => "POTA",
        SpotSource.Sota => "SOTA",
        SpotSource.DxCluster => "Cluster",
        SpotSource.DxWeb => "DX web",
        _ => "?",
    };

    private static string Health(IEnumerable<SpotFeedHealth> feeds) =>
        string.Join("  ", feeds.Select(f => $"{Source(f.Source)} {f.Status}{(f.Detail.Length == 0 ? "" : $" ({f.Detail})")}"));

    internal static string Render(SpotSnapshot snapshot, bool json)
    {
        if (json)
        {
            return JsonFormatter.Default.Format(snapshot);
        }
        var lines = new List<string> { Health(snapshot.Feeds) };
        if (snapshot.Spots.Count == 0)
        {
            lines.Add("No matching spots.");
        }
        else
        {
            lines.Add("UTC    Feed     Call              kHz Mode     Age   Site / report");
            foreach (var spot in snapshot.Spots)
            {
                string mode = spot.Mode.Length == 0 ? "?" : spot.ModeInferred ? spot.Mode + "?" : spot.Mode;
                string site = string.Join(',', spot.References);
                string range = spot.HasDistanceKm ? FormattableString.Invariant($" {spot.DistanceKm:F0} km") : "";
                string bearing = spot.HasBearingDeg ? FormattableString.Invariant($" {spot.BearingDeg:F0} deg") : "";
                string state = spot.Stale ? "STALE " : "";
                lines.Add(FormattableString.Invariant($"{spot.SpottedAt.ToDateTime():HH:mm}  {Source(spot.Source),-7}  {spot.Callsign,-11} {spot.FrequencyHz / 1000m,10:0.###} {mode,-7} {spot.AgeSeconds,4}s  {state}{site} {spot.SiteName}{range}{bearing} {spot.Spotter} {spot.Comment}").TrimEnd());
            }
            if (snapshot.Spots.Any(s => s.ModeInferred))
            {
                lines.Add("? after a mode means the engine inferred it from a comment.");
            }
            if (snapshot.Spots.Any(s => s.Source == SpotSource.DxWeb))
            {
                lines.Add("DX web spots from SpottedHam.com");
            }
        }
        return string.Join(Environment.NewLine, lines);
    }

    internal static async Task<int> RunAsync(GrpcChannel channel, string[] args, bool json, CancellationToken ct)
    {
        var client = new SpottingService.SpottingServiceClient(channel);
        try
        {
            if (args is ["status"])
            {
                var status = await client.GetSpotFeedStatusAsync(new GetSpotFeedStatusRequest(), cancellationToken: ct);
                Console.WriteLine(json ? JsonFormatter.Default.Format(status) : Health(status.Feeds));
                return 0;
            }
            var (filter, follow) = Parse(args);
            if (!follow)
            {
                var response = await client.GetSpotsAsync(new GetSpotsRequest { Filter = filter }, cancellationToken: ct);
                Console.WriteLine(Render(response.Snapshot, json));
                return 0;
            }
            using var stream = client.StreamSpots(new StreamSpotsRequest { Filter = filter }, cancellationToken: ct);
            await foreach (var frame in stream.ResponseStream.ReadAllAsync(ct))
            {
                Console.WriteLine(Render(frame.Snapshot, json));
            }
            return 0;
        }
        catch (Exception error) when (error is FormatException or ArgumentException)
        {
            Console.Error.WriteLine(error.Message);
            return 2;
        }
        catch (RpcException error) when (error.StatusCode == StatusCode.Unimplemented)
        {
            Console.Error.WriteLine("This engine does not support live spots.");
            return 1;
        }
        catch (RpcException error) when (error.StatusCode == StatusCode.Cancelled && ct.IsCancellationRequested)
        {
            return 130;
        }
    }
}
