using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;
using QsoRipper.Services;
using QsoRipper.Shared.Portable;

namespace QsoRipper.Gui.Inspection;

// The capture process must never contact an engine, a live catalog, or a logbook.
internal sealed class UxActivityClient : IActivityClient
{
    public Task<SpotSnapshot> GetSpotsAsync(CancellationToken ct)
    {
        var result = new SpotSnapshot
        {
            Feeds =
            {
                new SpotFeedHealth { Source = SpotSource.Pota, Status = SpotFeedStatus.Connected },
                new SpotFeedHealth { Source = SpotSource.Sota, Status = SpotFeedStatus.Connected },
            },
        };
        var start = new DateTime(2026, 6, 5, 18, 24, 0, DateTimeKind.Utc);
        void Add(SpotSource feed, string call, ulong hz, Band band, string mode, string reference, string name, int age, int km, int bearing)
        {
            result.Spots.Add(new Spot
            {
                Source = feed,
                Callsign = call,
                Band = band,
                FrequencyHz = hz,
                Mode = mode,
                AgeSeconds = (uint)age * 60,
                SpottedAt = Timestamp.FromDateTime(start.AddMinutes(-age)),
                References = { reference },
                SiteName = name,
                DistanceKm = km,
                BearingDeg = bearing,
            });
        }
        Add(SpotSource.Pota, "K7HNT/P", 14_062_500, Band._20M, "CW", "US-0015", "Cedar Ridge State Park", 1, 327, 175);
        result.Spots[0].References.Add("US-10000");
        result.Spots[0].Comment = "Summit near the west trail. Listening up 1 kHz.";
        Add(SpotSource.Sota, "K7HNT/P", 14_062_500, Band._20M, "CW", "W7O/CC-002", "Cedar Ridge", 2, 327, 175);
        Add(SpotSource.Pota, "N5TST", 7_265_000, Band._40M, "SSB", "US-3456", "Lake State Park", 3, 2160, 122);
        Add(SpotSource.Sota, "W7SUM/P", 14_071_000, Band._20M, "FT8", "W7O/CC-001", "North Peak", 4, 124, 181);
        Add(SpotSource.Pota, "W1UNK", 14_256_000, Band._20M, "", "US-9034", "Harbor State Park", 6, 4170, 71);
        Add(SpotSource.Pota, "K6TST/P", 7_056_500, Band._40M, "CW", "US-0455", "Lakeside State Park", 12, 762, 167);
        result.Spots[5].ModeInferred = true;
        Add(SpotSource.Sota, "W7TST", 144_200_000, Band._2M, "SSB", "W7W/LC-001", "West Peak", 18, 78, 110);
        return Task.FromResult(result);
    }

    public async Task<GetSpotContextResponse> GetSpotContextAsync(Spot spot, CancellationToken ct) => new()
    {
        Current = spot.AgeSeconds < 900,
        TuningEnabled = true,
        WorkedBefore = spot.Callsign == "K7HNT/P",
        Companion = (await GetSpotsAsync(ct)).Spots.FirstOrDefault(s => s.Source != spot.Source && s.Callsign == spot.Callsign),
        RadioMode = spot.ModeInferred || spot.Mode == "FT8" ? "" : spot.Mode,
    };

    public Task<TuneSpotResponse> TuneSpotAsync(Spot spot, CancellationToken ct) =>
        Task.FromResult(new TuneSpotResponse { FrequencyHz = spot.FrequencyHz, RadioMode = spot.Mode });

    private static readonly ActivityLocation Park = new()
    {
        Program = ActivityProgram.Pota,
        Reference = "US-0001",
        DisplayName = "Harbor Point State Park",
        Grid = "CN87",
        Region = "US-WA",
    };

    private static readonly ActivityLocation Summit = new()
    {
        Program = ActivityProgram.Sota,
        Reference = "W7O/CC-001",
        DisplayName = "North Peak",
        Grid = "CN85",
        Region = "W7O",
    };

    private readonly ActivationSession _active = new()
    {
        SessionId = "264873c3-eda0-4002-8a60-e052c73a2538",
        StationSnapshot = new() { StationCallsign = "K7TST", ActivityLocation = Park },
        Program = ActivityProgram.Pota,
        Status = ActivationStatus.Active,
        References = { Park.Reference, "US-0002" },
        StartedAt = Timestamp.FromDateTime(DateTime.UtcNow.AddMinutes(-78)),
    };

    private readonly ActivationSession _stopped = new()
    {
        SessionId = "ec231ffa-9ba5-4288-b079-81ca4818f8a8",
        StationSnapshot = new() { StationCallsign = "K7TST", ActivityLocation = Summit },
        Program = ActivityProgram.Sota,
        Status = ActivationStatus.Closed,
        References = { Summit.Reference },
        StartedAt = Timestamp.FromDateTime(DateTime.UtcNow.AddDays(-1).AddMinutes(-32)),
        EndedAt = Timestamp.FromDateTime(DateTime.UtcNow.AddDays(-1)),
    };

    internal ulong ActiveCount { get; set; } = 14;

    public Task<GetActiveActivationResponse> ActiveAsync(CancellationToken ct) =>
        Task.FromResult(new GetActiveActivationResponse { Session = _active, QsoCount = ActiveCount });

    public Task<ListActivationsResponse> ListAsync(uint offset, uint limit, CancellationToken ct) =>
        Task.FromResult(new ListActivationsResponse { Sessions = { _active, _stopped } });

    public Task<GetActivationResponse> GetAsync(string id, CancellationToken ct) =>
        Task.FromResult(id == _active.SessionId ? new GetActivationResponse { Session = _active, QsoCount = ActiveCount }
            : new GetActivationResponse { Session = _stopped, QsoCount = 7 });

    public Task<ActivityLocation?> LookupAsync(ActivityProgram program, string reference, CancellationToken ct)
    {
        var site = program == ActivityProgram.Pota ? Park : Summit;
        return Task.FromResult(reference == site.Reference ? site : null);
    }

    public Task<SearchActivitiesResponse> SearchAsync(ActivityProgram program, string query, CancellationToken ct) =>
        Task.FromResult(new SearchActivitiesResponse { Locations = { program == ActivityProgram.Pota ? Park : Summit } });

    public Task<ActivityCatalogStatus> CatalogAsync(ActivityProgram program, bool refresh, CancellationToken ct) =>
        Task.FromResult(new ActivityCatalogStatus { Program = program, LocationCount = 125, Stale = true });

    public Task<ActivationSession> StartAsync(StartActivationRequest request, CancellationToken ct) => throw new InvalidOperationException();
    public Task<ActivationSession> TransitionAsync(ActivationSession session, bool resume, CancellationToken ct) => throw new InvalidOperationException();
    public Task<QsoRecord> AssignAsync(SetQsoActivationRequest request, CancellationToken ct) => throw new InvalidOperationException();
    public IAsyncEnumerable<QsoRecord> MembersAsync(string id, CancellationToken ct) => throw new InvalidOperationException();
    public Task ExportAsync(string id, string output, CancellationToken ct) => throw new InvalidOperationException();
}
