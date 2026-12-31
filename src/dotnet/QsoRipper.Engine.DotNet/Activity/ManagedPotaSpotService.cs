using System.Diagnostics.CodeAnalysis;
using System.Globalization;
using System.Text.Json;
using Grpc.Core;
using QsoRipper.Services;
using QsoRipper.Shared.Validation;

namespace QsoRipper.Engine.DotNet;

[SuppressMessage("Performance", "CA1812:Avoid uninstantiated internal classes", Justification = "Activated by ASP.NET Core gRPC.")]
internal sealed class ManagedPotaSpotService : PotaSpotService.PotaSpotServiceBase
{
    private static readonly Uri FeedUri = new("https://api.pota.app/spot/activator");
    public override async Task<MatchPotaSpotResponse> MatchPotaSpot(MatchPotaSpotRequest request, ServerCallContext context)
    {
        return await SpotFeed.ReadAsync("POTA", FeedUri, request.Callsign, request.Mode, request.FrequencyHz,
            bytes => Match(bytes, request, DateTimeOffset.UtcNow), context.CancellationToken);
    }

    internal static MatchPotaSpotResponse Match(byte[] bytes, MatchPotaSpotRequest query, DateTimeOffset now)
    {
        using var document = JsonDocument.Parse(bytes);
        if (document.RootElement.ValueKind != JsonValueKind.Array)
        {
            throw new JsonException();
        }
        var parks = new SortedSet<string>(StringComparer.Ordinal);
        foreach (var row in document.RootElement.EnumerateArray())
        {
            if (row.ValueKind != JsonValueKind.Object ||
                !string.Equals(Text(row, "activator"), query.Callsign.Trim(), StringComparison.OrdinalIgnoreCase) ||
                !string.Equals(Text(row, "mode"), query.Mode.Trim(), StringComparison.OrdinalIgnoreCase) ||
                !row.TryGetProperty("frequency", out var frequency) ||
                !decimal.TryParse(frequency.ToString().Trim(), NumberStyles.AllowDecimalPoint, CultureInfo.InvariantCulture, out var khz) ||
                khz != query.FrequencyHz / 1000m ||
                !DateTimeOffset.TryParseExact(Text(row, "spotTime"), "yyyy-MM-dd'T'HH:mm:ss.FFFFFFFK",
                    CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var at))
            {
                continue;
            }
            if ((row.TryGetProperty("invalid", out var invalid) && invalid.ValueKind is not (JsonValueKind.Null or JsonValueKind.False)) ||
                (row.TryGetProperty("expire", out var expiry) &&
                (expiry.ValueKind != JsonValueKind.Number || !expiry.TryGetInt64(out var remaining) || remaining <= 0)))
            {
                continue;
            }
            var reference = Text(row, "reference")?.ToUpperInvariant();
            if (reference != null && at <= now && (now - at).TotalMinutes < 15 && ActivitySite.IsPark(reference))
            {
                parks.Add(reference);
                if (Text(row, "otherReferences") is { } others)
                {
                    foreach (var park in others.ToUpperInvariant().Split(',', StringSplitOptions.TrimEntries))
                    {
                        if (ActivitySite.IsPark(park))
                        {
                            parks.Add(park);
                        }
                    }
                }
            }
        }
        return new MatchPotaSpotResponse { References = { parks } };
    }

    private static string? Text(JsonElement row, string key) =>
        row.TryGetProperty(key, out var value) && value.ValueKind == JsonValueKind.String ? value.GetString()?.Trim() : null;
}

internal static class SpotFeed
{
    private static readonly HttpClient Feed = new(new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false, CheckCertificateRevocationList = true })
    {
        Timeout = TimeSpan.FromSeconds(4),
        MaxResponseContentBufferSize = 4_194_304,
    };

    internal static async Task<byte[]> LoadAsync(Uri uri, string? path, CancellationToken ct, HttpClient? client = null)
    {
        if (path != null)
        {
            await using var file = File.OpenRead(path);
            if (file.Length > Feed.MaxResponseContentBufferSize)
            {
                throw new InvalidDataException();
            }
            var bytes = new byte[file.Length];
            await file.ReadExactlyAsync(bytes, ct);
            return bytes;
        }
        using var response = await (client ?? Feed).GetAsync(uri, ct);
        response.EnsureSuccessStatusCode();
        return await response.Content.ReadAsByteArrayAsync(ct);
    }

    internal static async Task<T> ReadAsync<T>(string program, Uri uri, string call, string mode, ulong hz, Func<byte[], T> parse, CancellationToken ct)
    {
        if (Environment.GetEnvironmentVariable($"QSORIPPER_{program}_SPOTS_ENABLED") != "1")
        {
            throw new RpcException(new Status(StatusCode.FailedPrecondition, "Spots disabled"));
        }
        if (string.IsNullOrWhiteSpace(call) || string.IsNullOrWhiteSpace(mode) || hz == 0)
        {
            throw new RpcException(new Status(StatusCode.InvalidArgument, "Specify callsign, frequency and mode"));
        }
        try
        {
            var path = Environment.GetEnvironmentVariable($"QSORIPPER_{program}_SPOTS_FILE");
            return parse(await LoadAsync(uri, path, ct));
        }
        catch (Exception ex) when (ex is HttpRequestException or JsonException or OperationCanceledException or IOException
            or InvalidDataException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
        {
            throw new RpcException(new Status(StatusCode.Unavailable, "Spot feed unavailable"));
        }
    }
}

[SuppressMessage("Performance", "CA1812:Avoid uninstantiated internal classes", Justification = "Activated by ASP.NET Core gRPC.")]
internal sealed class ManagedSotaSpotService : SotaSpotService.SotaSpotServiceBase
{
    private static readonly Uri FeedUri = new("https://api2.sota.org.uk/api/spots/100/all/all");

    public override async Task<MatchSotaSpotResponse> MatchSotaSpot(MatchSotaSpotRequest request, ServerCallContext context)
    {
        return await SpotFeed.ReadAsync("SOTA", FeedUri, request.Callsign, request.Mode, request.FrequencyHz,
            bytes => Match(bytes, request, DateTimeOffset.UtcNow), context.CancellationToken);
    }

    internal static MatchSotaSpotResponse Match(byte[] bytes, MatchSotaSpotRequest query, DateTimeOffset now)
    {
        using var document = JsonDocument.Parse(bytes);
        if (document.RootElement.ValueKind != JsonValueKind.Array)
        {
            throw new JsonException();
        }
        var matches = new SortedDictionary<string, DateTimeOffset>(StringComparer.Ordinal);
        var stops = new Dictionary<string, DateTimeOffset>(StringComparer.Ordinal);
        foreach (var row in document.RootElement.EnumerateArray())
        {
            if (row.ValueKind != JsonValueKind.Object ||
                !string.Equals(Text(row, "activatorCallsign"), query.Callsign.Trim(), StringComparison.OrdinalIgnoreCase) ||
                !DateTimeOffset.TryParseExact(Text(row, "timeStamp"), "yyyy-MM-dd'T'HH:mm:ss.FFFFFFFK",
                    CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var at) ||
                at > now || (now - at).TotalMinutes >= 15)
            {
                continue;
            }
            var site = Text(row, "summitCode").ToUpperInvariant();
            if (!ActivitySite.IsSummit(site))
            {
                continue;
            }
            // QRT cancels earlier spots at the same summit, even if the feed is out of order.
            var stopped = string.Equals(Text(row, "type"), "QRT", StringComparison.OrdinalIgnoreCase);
            if (!stopped && (!string.Equals(Text(row, "mode"), query.Mode.Trim(), StringComparison.OrdinalIgnoreCase) ||
                !row.TryGetProperty("frequency", out var frequency) ||
                !decimal.TryParse(frequency.ToString().Trim(), NumberStyles.AllowDecimalPoint, CultureInfo.InvariantCulture, out var mhz) ||
                mhz != query.FrequencyHz / 1_000_000m))
            {
                continue;
            }
            IDictionary<string, DateTimeOffset> target = stopped ? stops : matches;
            if (!target.TryGetValue(site, out var previous) || previous < at)
            {
                target[site] = at;
            }
        }
        var result = new MatchSotaSpotResponse();
        foreach (var (site, at) in matches)
        {
            if (!stops.TryGetValue(site, out var stop) || stop < at)
            {
                result.References.Add(site);
            }
        }
        return result;
    }

    private static string Text(JsonElement row, string key) =>
        row.TryGetProperty(key, out var value) && value.ValueKind == JsonValueKind.String ? value.GetString()?.Trim() ?? "" : "";
}
