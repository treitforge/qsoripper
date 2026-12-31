using System.IO.Enumeration;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Services;
using Timestamp = Google.Protobuf.WellKnownTypes.Timestamp;

namespace QsoRipper.Engine.DotNet;

internal sealed class SpotMonitor
{
    private readonly Lock _gate = new();
    private int _tuning;

    internal bool TuningEnabled { get; init; }
    internal bool TryBeginTune() => Interlocked.Exchange(ref _tuning, 1) == 0;
    internal void EndTune() => Interlocked.Exchange(ref _tuning, 0);
    private readonly Dictionary<SpotSource, SpotFeedHealth> _feeds = Enum.GetValues<SpotSource>()
        .Where(s => s != SpotSource.Unspecified)
        .ToDictionary(s => s, s => new SpotFeedHealth { Source = s, Status = SpotFeedStatus.Disabled });
    private readonly Dictionary<SpotSource, Spot[]> _rows = [];
    private TaskCompletionSource _next = new(TaskCreationOptions.RunContinuationsAsynchronously);

    internal Task Changed
    {
        get
        {
            lock (_gate)
            {
                return _next.Task;
            }
        }
    }

    internal SpotFeedHealth[] Feeds()
    {
        lock (_gate)
        {
            return [.. _feeds.Values.Select(f => f.Clone())];
        }
    }

    internal void Status(SpotSource source, SpotFeedStatus status, string detail = "")
    {
        lock (_gate)
        {
            var feed = _feeds[source];
            feed.Status = status;
            feed.Detail = detail;
            if (status == SpotFeedStatus.Connected)
            {
                feed.LastSuccess = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow);
            }
            _next.TrySetResult();
            _next = new(TaskCreationOptions.RunContinuationsAsynchronously);
        }
    }

    private static IOrderedEnumerable<Spot> Newest(IEnumerable<Spot> rows) => rows
        .OrderByDescending(s => s.SpottedAt)
        .ThenBy(s => s.Source)
        .ThenBy(s => s.Callsign, StringComparer.Ordinal)
        .ThenBy(s => s.FrequencyHz)
        .ThenBy(s => string.Join(',', s.References), StringComparer.Ordinal);

    private static Spot[] Bounded(IEnumerable<Spot> rows) => [.. Newest(rows)
        .DistinctBy(s => (s.SpottedAt, s.Callsign, s.FrequencyHz, string.Join(',', s.References)))
        .Take(512)];

    internal void Publish(SpotSource source, IEnumerable<Spot> rows)
    {
        var next = Bounded(rows);
        lock (_gate)
        {
            _rows[source] = source == SpotSource.DxCluster && _rows.TryGetValue(source, out var old)
                ? Bounded(old.Concat(next)) : next;
            Status(source, SpotFeedStatus.Connected);
        }
    }

    internal static SpotFilter Validate(SpotFilter? request, params SpotSource[] sources)
    {
        var filter = request?.Clone() ?? new SpotFilter();
        filter.Mode = filter.Mode.Trim().ToUpperInvariant();
        filter.CallsignPattern = filter.CallsignPattern.Trim().ToUpperInvariant();
        if (filter.MaxAgeSeconds > 3600 || filter.Limit > 1000 || filter.Mode.Length > 16 || filter.CallsignPattern.Length > 32 ||
            filter.Sources.Count > 4 || !Enum.IsDefined(filter.Band) ||
            filter.CallsignPattern.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not ('/' or '*' or '?')) ||
            filter.Mode.Any(c => !char.IsAsciiLetterOrDigit(c) && c != '-'))
        {
            throw new RpcException(new Status(StatusCode.InvalidArgument, "Invalid spot filter. Maximum age is 3600 seconds and limit is 1000."));
        }
        if (filter.Sources.Count == 0)
        {
            filter.Sources.AddRange(sources);
        }
        if (filter.Sources.Any(s => s == SpotSource.Unspecified || !Enum.IsDefined(s) || (sources.Length != 0 && !sources.Contains(s))))
        {
            throw new RpcException(new Status(StatusCode.InvalidArgument, "Invalid spot source for this request."));
        }
        if (filter.MaxAgeSeconds == 0)
        {
            filter.MaxAgeSeconds = 3600;
        }
        if (filter.Limit == 0)
        {
            filter.Limit = 200;
        }
        return filter;
    }

    internal SpotSnapshot Snapshot(SpotFilter query, GeoPoint? origin, DateTimeOffset now)
    {
        var result = new SpotSnapshot { SampledAt = Timestamp.FromDateTimeOffset(now) };
        Spot[][] rows;
        lock (_gate)
        {
            result.Feeds.AddRange(Feeds());
            rows = [.. _rows.Values];
        }
        var latest = new Dictionary<(string Call, ulong Hz, string Refs), uint>();
        foreach (var item in Newest(rows.SelectMany(batch => batch)))
        {
            if ((query.Sources.Count != 0 && !query.Sources.Contains(item.Source)) ||
                (query.Band != Band.Unspecified && item.Band != query.Band) ||
                (query.Mode.Length != 0 && item.Mode != query.Mode) ||
                (query.CallsignPattern.Length != 0 && !FileSystemName.MatchesSimpleExpression(query.CallsignPattern, item.Callsign, false)))
            {
                continue;
            }
            var elapsed = (now - item.SpottedAt.ToDateTimeOffset()).TotalSeconds;
            if (elapsed < 0 || elapsed >= query.MaxAgeSeconds)
            {
                continue;
            }
            uint age = (uint)elapsed;
            var key = (item.Callsign, item.FrequencyHz, string.Join(',', item.References));
            if (latest.TryGetValue(key, out var seen) && age - seen < 120)
            {
                continue;
            }
            latest[key] = age;
            var spot = item.Clone();
            spot.AgeSeconds = age;
            spot.Stale = age >= 900 || !result.Feeds.Any(f => f.Source == item.Source && f.Status == SpotFeedStatus.Connected);
            if (origin is not null && spot.Position is not null)
            {
                spot.DistanceKm = Geodesy.DistanceKm(origin, spot.Position);
                if (Geodesy.InitialBearingDeg(origin, spot.Position) is { } bearing)
                {
                    spot.BearingDeg = bearing;
                }
            }
            result.Spots.Add(spot);
            if (result.Spots.Count >= query.Limit)
            {
                break;
            }
        }
        return result;
    }
}
