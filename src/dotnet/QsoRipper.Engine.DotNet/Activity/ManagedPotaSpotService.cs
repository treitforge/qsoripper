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
    private static readonly HttpClient Feed = new(new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false, CheckCertificateRevocationList = true })
    {
        Timeout = TimeSpan.FromSeconds(4),
        MaxResponseContentBufferSize = 4_194_304,
    };

    public override async Task<MatchPotaSpotResponse> MatchPotaSpot(MatchPotaSpotRequest request, ServerCallContext context)
    {
        if (Environment.GetEnvironmentVariable("QSORIPPER_POTA_SPOTS_ENABLED") != "1")
        {
            throw new RpcException(new Status(StatusCode.FailedPrecondition, "POTA spots disabled"));
        }
        if (string.IsNullOrWhiteSpace(request.Callsign) || string.IsNullOrWhiteSpace(request.Mode) || request.FrequencyHz == 0)
        {
            throw new RpcException(new Status(StatusCode.InvalidArgument, "Specify callsign, frequency and mode"));
        }
        try
        {
            using var response = await Feed.GetAsync(FeedUri, context.CancellationToken);
            response.EnsureSuccessStatusCode();
            var bytes = await response.Content.ReadAsByteArrayAsync(context.CancellationToken);
            return Match(bytes, request, DateTimeOffset.UtcNow);
        }
        catch (Exception ex) when (ex is HttpRequestException or JsonException or OperationCanceledException)
        {
            throw new RpcException(new Status(StatusCode.Unavailable, "POTA spots unavailable"));
        }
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
