using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using Google.Protobuf.WellKnownTypes;
using Microsoft.VisualBasic.FileIO;
using QsoRipper.Domain;

namespace QsoRipper.Engine.DotNet;

internal static class ActivityProvider
{
    internal const int MaxRows = 300_000;
    internal const string Invalid = "The catalog has an invalid format or no active locations.";
    private static readonly UTF8Encoding Utf8 = new(false, true);

    internal static bool ValidReference(ActivityProgram program, string value) => program switch
    {
        ActivityProgram.Pota => ActivityReferences.IsPark(value),
        ActivityProgram.Sota => ActivityReferences.IsSummit(value),
        _ => false,
    };

    private static DateOnly Day(string value) => DateOnly.ParseExact(value, "dd/MM/yyyy", CultureInfo.InvariantCulture);

    private static double? Number(string value) =>
        double.TryParse(value, NumberStyles.Float, CultureInfo.InvariantCulture, out double n) && double.IsFinite(n) ? n : null;

    private static GeoPoint? Point(string lat, string lon)
    {
        if (Number(lat) is double latitude and >= -90 and <= 90 && Number(lon) is double longitude and >= -180 and <= 180)
        {
            return new GeoPoint { Latitude = latitude, Longitude = longitude };
        }
        return null;
    }

    private static string Grid(GeoPoint point)
    {
        int x = Math.Min((int)((point.Longitude + 180) * 12), 4319);
        int y = Math.Min((int)((point.Latitude + 90) * 24), 4319);
        return new string([(char)('A' + x / 240), (char)('A' + y / 240),
            (char)('0' + x / 24 % 10), (char)('0' + y / 24 % 10),
            (char)('A' + x % 24), (char)('A' + y % 24)]);
    }

    private static ActivityLocation? ReadLocation(ActivityProgram program, Dictionary<string, int> header, string[] row, DateOnly today)
    {
        string Get(string key) => header.TryGetValue(key, out int i) ? row[i].Trim() : throw new InvalidDataException(Invalid);
        var site = new ActivityLocation { Program = program };
        if (program == ActivityProgram.Pota)
        {
            if (Get("active") != "1")
            {
                return null;
            }
            site.Reference = Get("reference").ToUpperInvariant();
            site.DisplayName = Get("name");
            site.Region = Get("locationDesc");
            site.Coordinates = Point(Get("latitude"), Get("longitude"));
            var supplied = Get("grid");
            if (supplied.Length is 4 or 6 or 8 && Ascii.IsValid(supplied))
            {
                try
                {
                    Geodesy.MaidenheadToGeoPoint(supplied);
                    site.Grid = supplied.ToUpperInvariant();
                }
                catch (ArgumentException)
                {
                    // A malformed grid does not invalidate a usable coordinate pair.
                }
            }
        }
        else
        {
            if (today < Day(Get("ValidFrom")) || today > Day(Get("ValidTo")))
            {
                return null;
            }
            site.Reference = Get("SummitCode").ToUpperInvariant();
            site.DisplayName = Get("SummitName");
            site.Region = Get("RegionName");
            site.Association = Get("AssociationName");
            site.Coordinates = Point(Get("Latitude"), Get("Longitude"));
            if (Number(Get("AltM")) is double altitude)
            {
                site.AltitudeMeters = altitude;
            }
        }
        if (!ValidReference(program, site.Reference) || site.DisplayName.Length == 0)
        {
            return null;
        }
        if (site.Grid.Length == 0 && site.Coordinates is not null)
        {
            site.Grid = Grid(site.Coordinates);
        }
        return site;
    }

    internal static ActivityCatalogSnapshot Parse(ActivityProgram program, string source, byte[] bytes, DateTimeOffset now)
    {
        string text = Utf8.GetString(bytes).TrimStart('\uFEFF');
        if (program == ActivityProgram.Sota && text.StartsWith("SOTA Summits List", StringComparison.Ordinal))
        {
            text = text[(text.IndexOf('\n', StringComparison.Ordinal) + 1)..];
        }
        text = text.Replace('\t', ' ');
        int rows = 0;
        foreach (var line in text.AsSpan().EnumerateLines())
        {
            if (rows++ > MaxRows + 1 || Utf8.GetByteCount(line) > 4096
                || line.Count('"') % 2 != 0 || line.Count(',') > 128)
            {
                throw new InvalidDataException(Invalid);
            }
            foreach (char c in line)
            {
                if (char.IsControl(c))
                {
                    throw new InvalidDataException(Invalid);
                }
            }
        }

        using var input = new StringReader(text);
        using var csv = new TextFieldParser(input) { Delimiters = [","], HasFieldsEnclosedInQuotes = true };
        var columns = csv.ReadFields() ?? throw new InvalidDataException(Invalid);
        var header = columns.Select((key, i) => (key, i)).ToDictionary(p => p.key, p => p.i, StringComparer.Ordinal);
        var snapshot = new ActivityCatalogSnapshot
        {
            Program = program,
            Source = source,
            SourceVersion = Convert.ToHexStringLower(SHA256.HashData(bytes)),
            RefreshedAt = Timestamp.FromDateTimeOffset(now),
        };
        var today = DateOnly.FromDateTime(now.UtcDateTime);
        var sites = new Dictionary<string, ActivityLocation>(StringComparer.Ordinal);
        while (csv.ReadFields() is { } row)
        {
            if (row.Length != header.Count)
            {
                throw new InvalidDataException(Invalid);
            }
            if (ReadLocation(program, header, row, today) is { } site)
            {
                sites.TryAdd(site.Reference, site);
            }
        }
        if (sites.Count is 0 or > MaxRows)
        {
            throw new InvalidDataException(Invalid);
        }
        snapshot.Locations.AddRange(sites.Values.OrderBy(s => s.Reference, StringComparer.Ordinal));
        return snapshot;
    }
}
