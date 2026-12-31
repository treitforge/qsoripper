using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Engine.RigControl;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet;

internal static class SpotSelection
{
    internal static Spot Validate(Spot? spot)
    {
        if (spot is null || !SpotParser.ValidCall(spot.Callsign) || spot.Callsign.Any(char.IsAsciiLetterLower) ||
            spot.Mode.Length > 16 || spot.FrequencyHz == 0 || spot.Band != BandMapping.FrequencyHzToBand(spot.FrequencyHz) ||
            spot.SpottedAt is null || spot.SpottedAt.Seconds is < -62135596800 or > 253402300799 || spot.SpottedAt.Nanos is < 0 or > 999999999 ||
            !(spot.Source switch
            {
                SpotSource.Pota => spot.References.Count is >= 1 and <= 32 && spot.References.All(r => ActivityReferences.IsPark(r)),
                SpotSource.Sota => spot.References.Count == 1 && ActivityReferences.IsSummit(spot.References[0]),
                _ => false,
            }))
        {
            throw new RpcException(new Status(StatusCode.InvalidArgument, "Invalid spot selection."));
        }
        return spot;
    }

    private static string RadioMode(Spot spot) => spot.ModeInferred ? "" : spot.Mode switch
    {
        "CW" or "CWR" or "LSB" or "USB" or "FM" or "AM" or "RTTY" => spot.Mode,
        "SSB" when spot.FrequencyHz < 10_000_000 && spot.Band != Band._60M => "LSB",
        "SSB" => "USB",
        _ => "",
    };

    private static bool SameMode(Spot spot, QsoRecord qso) => spot.Mode switch
    {
        "USB" or "LSB" or "SSB" => qso.Mode == Mode.Ssb,
        "CW" or "CWR" => qso.Mode == Mode.Cw,
        "FT4" => qso.Mode == Mode.Mfsk && qso.Submode == "FT4",
        "PSK31" => qso.Mode == Mode.Psk && qso.Submode == "PSK31",
        "FM" => qso.Mode == Mode.Fm,
        "AM" => qso.Mode == Mode.Am,
        "RTTY" => qso.Mode == Mode.Rtty,
        "FT8" => qso.Mode == Mode.Ft8,
        _ => false,
    };

    private static bool Same(Spot a, Spot b) => a.Source == b.Source && a.Callsign == b.Callsign &&
        a.FrequencyHz == b.FrequencyHz && a.SpottedAt.Equals(b.SpottedAt) && a.References.Equals(b.References) &&
        a.Mode == b.Mode && a.ModeInferred == b.ModeInferred;

    internal static GetSpotContextResponse Context(SpotMonitor monitor, Spot selected, IEnumerable<QsoRecord> records,
        string? session, bool enabled, DateTimeOffset now)
    {
        var result = new GetSpotContextResponse { TuningEnabled = enabled, ActivationSessionId = session ?? "" };
        foreach (var row in records)
        {
            if (!string.Equals(row.WorkedCallsign, selected.Callsign, StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }
            result.WorkedBefore = true;
            bool thisVisit = !string.IsNullOrEmpty(session) && row.ActivationSessionId == session;
            result.WorkedThisVisit |= thisVisit;
            result.PossibleDuplicate |= row.Band == selected.Band && SameMode(selected, row) && (thisVisit ||
                (string.IsNullOrEmpty(session) && row.UtcTimestamp?.ToDateTime().Date == now.UtcDateTime.Date &&
                 selected.References.Any(r => row.PotaRefs.Contains(r) || row.SotaRef == r)));
        }
        var filter = SpotMonitor.Validate(new SpotFilter { CallsignPattern = selected.Callsign, MaxAgeSeconds = 900, Limit = 1000 },
            SpotSource.Pota, SpotSource.Sota);
        var snapshot = monitor.Snapshot(filter, null, now);
        var current = snapshot.Spots.FirstOrDefault(s => !s.Stale && Same(s, selected));
        if (current is null)
        {
            return result;
        }
        result.Current = true;
        result.RadioMode = RadioMode(current);
        var candidates = snapshot.Spots.Where(s => !s.Stale && s.Source != current.Source &&
            s.FrequencyHz == current.FrequencyHz && s.Mode.Length > 0 && s.Mode == current.Mode &&
            Math.Abs((long)s.AgeSeconds - current.AgeSeconds) < 120).Take(2).ToArray();
        if (candidates.Length == 1)
        {
            result.Companion = candidates[0];
        }
        return result;
    }
}
