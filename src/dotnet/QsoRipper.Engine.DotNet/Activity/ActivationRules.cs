using System.Text;
using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet;

internal static class ActivationRules
{
    internal static Timestamp Now() =>
        Timestamp.FromDateTimeOffset(DateTimeOffset.FromUnixTimeMilliseconds(DateTimeOffset.UtcNow.ToUnixTimeMilliseconds()));

    internal static string Id(string input)
    {
        if (input.Length != 36 || !Guid.TryParseExact(input, "D", out var value) || value == Guid.Empty)
        {
            throw new ArgumentException("Use a non-nil UUID in hyphenated form.");
        }
        return value.ToString("D");
    }

    private static string Operator(StationProfile profile) =>
        (string.IsNullOrWhiteSpace(profile.OperatorCallsign) ? profile.StationCallsign : profile.OperatorCallsign)
            .Trim().ToUpperInvariant();

    internal static string ContextId(StationProfile profile) =>
        $"{profile.StationCallsign.Trim().ToUpperInvariant()}|{Operator(profile)}|{profile.ProfileName.Trim()}";

    internal static StartActivationRequest Normalize(StartActivationRequest request)
    {
        if (Encoding.UTF8.GetByteCount(request.Notes) > 4096 || request.Notes.Contains('\0', StringComparison.Ordinal))
        {
            throw new ArgumentException("Use at most 4096 bytes of notes without NUL.");
        }
        if (request.References.Count is < 1 or > 33)
        {
            throw new ArgumentException("Specify up to 32 parks and one summit.");
        }
        var result = new StartActivationRequest
        {
            OperationId = Id(request.OperationId),
            Program = request.Program,
            Notes = request.Notes,
        };
        int parks = 0, summits = 0;
        foreach (var input in request.References)
        {
            if (input.Length > 64 || !Ascii.IsValid(input))
            {
                throw new ArgumentException("Invalid activity reference.");
            }
            var reference = input.Trim(' ', '\t', '\r', '\n', '\f').ToUpperInvariant();
            if (ActivityReferences.IsPark(reference))
            {
                parks++;
            }
            else if (ActivityReferences.IsSummit(reference))
            {
                summits++;
            }
            else
            {
                throw new ArgumentException("Invalid activity reference.");
            }
            if ((result.References.Count == 0 && !ActivityProvider.ValidReference(request.Program, reference)) || parks > 32 || summits > 1)
            {
                throw new ArgumentException("Invalid program or activity reference.");
            }
            if (!result.References.Contains(reference))
            {
                result.References.Add(reference);
            }
        }
        return result;
    }

    internal static ActivationSession Create(StationProfile profile, StartActivationRequest request, ActivityLocation? site)
    {
        var station = profile.StationCallsign.Trim().ToUpperInvariant();
        var op = Operator(profile);
        if (station.Length == 0 || station.Contains('|', StringComparison.Ordinal) || op.Contains('|', StringComparison.Ordinal))
        {
            throw new NoActiveStationProfileException();
        }
        var first = request.References[0];
        var location = site is not null && site.Program == request.Program && site.Reference == first
            ? site.Clone()
            : new ActivityLocation { Program = request.Program, Reference = first };
        var snapshot = new StationSnapshot
        {
            StationCallsign = station,
            OperatorCallsign = op,
            ActivityLocation = location,
        };
        if (profile.HasProfileName)
        { snapshot.ProfileName = profile.ProfileName; }
        if (profile.HasOperatorName)
        { snapshot.OperatorName = profile.OperatorName; }
        if (location.Grid.Length > 0)
        { snapshot.Grid = location.Grid; }
        if (location.Coordinates is { } point)
        {
            snapshot.Latitude = point.Latitude;
            snapshot.Longitude = point.Longitude;
        }
        if (location.HasAltitudeMeters)
        { snapshot.AltitudeMeters = location.AltitudeMeters; }

        var stamp = Now();
        return new ActivationSession
        {
            SessionId = Guid.NewGuid().ToString("D"),
            StartOperationId = request.OperationId,
            StationContextId = ContextId(profile),
            StationSnapshot = snapshot,
            Program = request.Program,
            References = { request.References },
            Status = ActivationStatus.Active,
            StartedAt = stamp,
            CreatedAt = stamp.Clone(),
            UpdatedAt = stamp.Clone(),
            Notes = request.Notes,
            Revision = 1,
        };
    }

    internal static StationProfile EffectiveProfile(ActivationSession session)
    {
        var snapshot = session.StationSnapshot;
        var profile = new StationProfile { StationCallsign = snapshot.StationCallsign };
        if (snapshot.HasOperatorCallsign)
        { profile.OperatorCallsign = snapshot.OperatorCallsign; }
        if (snapshot.HasProfileName)
        { profile.ProfileName = snapshot.ProfileName; }
        if (snapshot.HasOperatorName)
        { profile.OperatorName = snapshot.OperatorName; }
        if (snapshot.HasGrid)
        { profile.Grid = snapshot.Grid; }
        if (snapshot.HasLatitude)
        { profile.Latitude = snapshot.Latitude; }
        if (snapshot.HasLongitude)
        { profile.Longitude = snapshot.Longitude; }
        return profile;
    }

    internal static void Link(QsoRecord qso, ActivationSession session, bool replace)
    {
        var parks = session.References.Where(r => ActivityReferences.IsPark(r)).ToArray();
        var summit = session.References.FirstOrDefault(r => ActivityReferences.IsSummit(r));
        if (session.References.Count == 0 || !ActivityProvider.ValidReference(session.Program, session.References[0]) ||
            parks.Length + (summit is null ? 0 : 1) != session.References.Count ||
            (!replace && parks.Length != 0 && qso.MyPotaRefs.Count != 0 && !qso.MyPotaRefs.SequenceEqual(parks)) ||
            (!replace && summit is not null && qso.HasMySotaRef && qso.MySotaRef != summit))
        {
            throw new InvalidOperationException("The local references conflict with this activation.");
        }
        if (parks.Length != 0)
        {
            qso.MyPotaRefs.Clear();
            qso.MyPotaRefs.AddRange(parks);
        }
        if (summit is not null)
        {
            qso.MySotaRef = summit;
        }
        qso.ActivationSessionId = session.SessionId;
    }
}
