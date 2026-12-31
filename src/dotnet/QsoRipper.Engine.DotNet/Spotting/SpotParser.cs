using System.Globalization;
using System.Text;
using System.Text.Json;
using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;
using QsoRipper.Engine.RigControl;
using QsoRipper.Shared.Validation;

namespace QsoRipper.Engine.DotNet;

internal static class SpotParser
{
    private static string Read(JsonElement row, string key) =>
        row.TryGetProperty(key, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString()?.Trim() ?? "" : "";

    private static string Clean(string value, int limit)
    {
        var result = new StringBuilder();
        foreach (var c in value.EnumerateRunes())
        {
            if (Rune.IsControl(c) || c.Value is >= 0x202a and <= 0x202e or >= 0x2066 and <= 0x2069)
            {
                continue;
            }
            result.Append(c.ToString());
            if (--limit == 0)
            {
                break;
            }
        }
        return result.ToString();
    }

    internal static bool ValidCall(string call) =>
        call.Length is >= 2 and <= 32 && call.All(c => char.IsAsciiLetterOrDigit(c) || c == '/') &&
        call.Any(char.IsAsciiDigit) && call.Any(char.IsAsciiLetter);

    private static string Infer(string comment)
    {
        string found = "";
        var upper = comment.ToUpperInvariant();
        for (int i = 0; i < upper.Length; i++)
        {
            int start = i;
            while (i < upper.Length && char.IsAsciiLetterOrDigit(upper[i]))
            {
                i++;
            }
            var word = upper[start..i];
            if (word is "CW" or "SSB" or "USB" or "LSB" or "FM" or "AM" or "FT8" or "FT4" or "RTTY" or "PSK31")
            {
                if (found.Length > 0 && found != word)
                {
                    return "";
                }
                found = word;
            }
        }
        return found;
    }

    private static ulong Hertz(string value, decimal scale)
    {
        if (value.Length == 0 || !char.IsAsciiDigit(value[0]) ||
            !decimal.TryParse(value, NumberStyles.AllowDecimalPoint, CultureInfo.InvariantCulture, out var number) ||
            number <= 0 || number > 7_500_000_000_000m / scale)
        {
            return 0;
        }
        decimal hz = number * scale;
        return decimal.Truncate(hz) == hz ? (ulong)hz : 0;
    }

    private static Spot? Create(SpotSource source, string call, ulong hz, DateTimeOffset at, string rawMode, string comment, string reporter)
    {
        if (!ValidCall(call) || hz == 0)
        {
            return null;
        }
        var mode = rawMode.ToUpperInvariant();
        if (mode.Length > 16 || mode.Any(c => !char.IsAsciiLetterOrDigit(c) && c != '-') ||
            mode is "UNKNOWN" or "OTHER" or "UNSPECIFIED" or "-")
        {
            mode = "";
        }
        var clean = Clean(comment, 256);
        bool missing = mode.Length == 0;
        if (missing)
        {
            mode = Infer(clean);
        }
        return new Spot
        {
            Source = source,
            Callsign = call.ToUpperInvariant(),
            FrequencyHz = hz,
            Band = BandMapping.FrequencyHzToBand(hz),
            Mode = mode,
            ModeInferred = missing && mode.Length != 0,
            SpottedAt = Timestamp.FromDateTimeOffset(at),
            Comment = clean,
            Spotter = Clean(reporter, 32),
        };
    }

    internal static GeoPoint? Point(double? latitude, double? longitude, string grid)
    {
        if (latitude is >= -90 and <= 90 && longitude is >= -180 and <= 180)
        {
            return new GeoPoint { Latitude = latitude.Value, Longitude = longitude.Value };
        }
        try
        {
            return string.IsNullOrEmpty(grid) ? null : Geodesy.MaidenheadToGeoPoint(grid);
        }
        catch (ArgumentException)
        {
            return null;
        }
    }

    private static double? Number(JsonElement row, string key) =>
        row.TryGetProperty(key, out var v) && double.TryParse(v.ToString(), NumberStyles.Float, CultureInfo.InvariantCulture, out var n) ? n : null;

    internal static List<Spot> ReadFeed(SpotSource source, byte[] bytes, DateTimeOffset now)
    {
        using var json = JsonDocument.Parse(bytes);
        try
        {
            return ReadRows(source, json.RootElement, now);
        }
        catch (InvalidOperationException error)
        {
            // JsonDocument defers some Unicode checks until the first read of a string.
            throw new JsonException("Invalid text in spot feed.", error);
        }
    }

    private static List<Spot> ReadRows(SpotSource source, JsonElement root, DateTimeOffset now)
    {
        bool web = source == SpotSource.DxWeb;
        bool park = source == SpotSource.Pota;
        if (web)
        {
            if (root.ValueKind != JsonValueKind.Object || !root.TryGetProperty("ok", out var ok) ||
                ok.ValueKind != JsonValueKind.True || !root.TryGetProperty("spots", out var list))
            {
                throw new JsonException();
            }
            root = list;
        }
        if (root.ValueKind != JsonValueKind.Array)
        {
            throw new JsonException();
        }
        var rows = new List<Spot>();
        var stops = new Dictionary<(string Call, string Ref), DateTimeOffset>();
        foreach (var row in root.EnumerateArray())
        {
            if (row.ValueKind != JsonValueKind.Object || (web && Read(row, "source") != "cluster") ||
                !DateTimeOffset.TryParseExact(Read(row, web ? "spotted_utc" : park ? "spotTime" : "timeStamp"),
                    "yyyy-MM-dd'T'HH:mm:ss.FFFFFFFK", CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var at)
                || at > now || (now - at).TotalHours >= 1)
            {
                continue;
            }
            var call = Read(row, web ? "callsign" : park ? "activator" : "activatorCallsign").ToUpperInvariant();
            string site = web ? "" : Read(row, park ? "reference" : "summitCode").ToUpperInvariant();
            if (!ValidCall(call) || (!web && !(park ? ActivitySite.IsPark(site) : ActivitySite.IsSummit(site))))
            {
                continue;
            }
            if (park && ((row.TryGetProperty("invalid", out var invalid) && invalid.ValueKind is not (JsonValueKind.Null or JsonValueKind.False)) ||
                (row.TryGetProperty("expire", out var expire) && (expire.ValueKind != JsonValueKind.Number || !expire.TryGetInt64(out var ttl) || ttl <= 0))))
            {
                continue;
            }
            if (source == SpotSource.Sota && string.Equals(Read(row, "type"), "QRT", StringComparison.OrdinalIgnoreCase))
            {
                if (!stops.TryGetValue((call, site), out var last) || at > last)
                {
                    stops[(call, site)] = at;
                }
                continue;
            }
            if (!row.TryGetProperty(web ? "frequency_mhz" : "frequency", out var frequency) ||
                Create(source, call, Hertz(frequency.ToString().Trim(), park ? 1000m : 1_000_000m), at, Read(row, "mode"),
                    Read(row, web ? "comment" : "comments"), Read(row, source == SpotSource.Sota ? "callsign" : "spotter")) is not { } spot)
            {
                continue;
            }
            if (!web)
            {
                spot.References.Add(site);
                if (park)
                {
                    foreach (var other in Read(row, "otherReferences").ToUpperInvariant().Split(',', StringSplitOptions.TrimEntries))
                    {
                        if (ActivitySite.IsPark(other) && !spot.References.Contains(other))
                        {
                            spot.References.Add(other);
                        }
                        if (spot.References.Count == 32)
                        {
                            break;
                        }
                    }
                }
                spot.SiteName = Clean(Read(row, park ? "parkName" : "summitName"), 128);
                string grid = Read(row, "grid6");
                if (Point(null, null, grid) is null)
                {
                    grid = Read(row, "grid4");
                }
                spot.Grid = Point(null, null, grid) is null ? "" : grid.ToUpperInvariant();
                spot.Position = Point(Number(row, "latitude"), Number(row, "longitude"), spot.Grid);
            }
            rows.Add(spot);
        }
        if (stops.Count > 0)
        {
            rows.RemoveAll(s => stops.TryGetValue((s.Callsign, s.References[0]), out var stop) && stop >= s.SpottedAt.ToDateTimeOffset());
        }
        return rows;
    }

    internal static Spot? Cluster(string line, DateTimeOffset now)
    {
        var words = line.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
        if (words.Length < 6 || !string.Equals(words[0], "DX", StringComparison.OrdinalIgnoreCase) ||
            !string.Equals(words[1], "de", StringComparison.OrdinalIgnoreCase))
        {
            return null;
        }
        int index = Array.FindLastIndex(words, word => word.Length == 5 && word.EndsWith('Z') && word.AsSpan(0, 4).IndexOfAnyExceptInRange('0', '9') < 0);
        if (index < 5 || !TimeOnly.TryParseExact(words[index], "HHmm'Z'", CultureInfo.InvariantCulture, DateTimeStyles.None, out var time))
        {
            return null;
        }
        var at = new DateTimeOffset(now.UtcDateTime.Date, TimeSpan.Zero).Add(time.ToTimeSpan());
        if (at > now)
        {
            at = at.AddDays(-1);
        }
        return (now - at).TotalHours >= 1 ? null : Create(SpotSource.DxCluster, words[4], Hertz(words[3], 1000m), at, "",
            string.Join(' ', words.Where((_, i) => i >= 5 && i != index)), words[2].TrimEnd(':'));
    }
}
