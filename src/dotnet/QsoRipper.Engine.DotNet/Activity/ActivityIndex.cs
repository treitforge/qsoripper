using QsoRipper.Domain;

namespace QsoRipper.Engine.DotNet;

internal sealed class ActivityIndex(ActivityCatalogSnapshot snapshot)
{
    internal ActivityCatalogSnapshot Snapshot { get; } = snapshot;

    private ActivityLocation Project(ActivityLocation site)
    {
        var result = site.Clone();
        result.Source = Snapshot.Source;
        result.SourceVersion = Snapshot.SourceVersion;
        return result;
    }

    private int LowerBound(string prefix)
    {
        var sites = Snapshot.Locations;
        int low = 0;
        int high = sites.Count;
        while (low < high)
        {
            int mid = low + (high - low) / 2;
            if (string.CompareOrdinal(sites[mid].Reference, prefix) < 0)
            {
                low = mid + 1;
            }
            else
            {
                high = mid;
            }
        }
        return low;
    }

    internal ActivityLocation? Lookup(string reference)
    {
        int at = reference.IndexOf('@', StringComparison.Ordinal);
        var key = at < 0 ? reference : reference[..at];
        int i = LowerBound(key);
        if (i == Snapshot.Locations.Count || Snapshot.Locations[i].Reference != key)
        {
            return null;
        }
        var site = Snapshot.Locations[i];
        if (at >= 0 && !site.Region.Split(',', StringSplitOptions.TrimEntries)
            .Contains(reference[(at + 1)..], StringComparer.OrdinalIgnoreCase))
        {
            return null;
        }
        var result = Project(site);
        result.Reference = reference;
        return result;
    }

    internal List<ActivityLocation> Search(string query, int limit)
    {
        var sites = Snapshot.Locations;
        var prefix = query.ToUpperInvariant();
        var results = new List<ActivityLocation>(limit);
        if (Lookup(prefix) is { } exact)
        {
            results.Add(exact);
        }
        for (int i = LowerBound(prefix); i < sites.Count && results.Count < limit; i++)
        {
            var site = sites[i];
            if (!site.Reference.StartsWith(prefix, StringComparison.Ordinal))
            {
                break;
            }
            if (site.Reference != prefix)
            {
                results.Add(Project(site));
            }
        }
        foreach (var site in sites)
        {
            if (results.Count == limit)
            {
                break;
            }
            if (!site.Reference.StartsWith(prefix, StringComparison.Ordinal)
                && site.DisplayName.Contains(query, StringComparison.OrdinalIgnoreCase))
            {
                results.Add(Project(site));
            }
        }
        return results;
    }

    internal List<NearbyActivity> Nearby(GeoPoint origin, double radius, int limit)
    {
        return Snapshot.Locations
            .Where(s => s.Coordinates is not null && Math.Abs(s.Coordinates.Latitude - origin.Latitude) * 111 <= radius)
            .Select(s => (Site: s, Distance: Geodesy.DistanceKm(origin, s.Coordinates)))
            .Where(pair => pair.Distance <= radius)
            .OrderBy(pair => pair.Distance)
            .ThenBy(pair => pair.Site.Reference, StringComparer.Ordinal)
            .Take(limit)
            .Select(pair =>
            {
                var result = new NearbyActivity { Location = Project(pair.Site), DistanceKm = pair.Distance };
                if (Geodesy.InitialBearingDeg(origin, pair.Site.Coordinates) is double bearing)
                {
                    result.BearingDegrees = bearing;
                }
                return result;
            }).ToList();
    }
}
