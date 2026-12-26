using QsoRipper.Domain;

namespace QsoRipper.Shared.Validation;

internal static class ContactValidation
{
    // Validate changed groups independently so an unrelated edit can preserve legacy values.
    internal static string? GetError(QsoRecord qso, QsoRecord? previous = null)
    {
        if ((qso.UtcTimestamp != previous?.UtcTimestamp || qso.UtcEndTimestamp != previous?.UtcEndTimestamp)
            && qso.UtcTimestamp is { } start && qso.UtcEndTimestamp is { } end && end < start)
        {
            return "utc_end_timestamp must not precede utc_timestamp.";
        }

        return CheckSide(qso, previous, receive: false)
            ?? CheckSide(qso, previous, receive: true)
            ?? CheckReport("rst_sent", qso.RstSent, previous?.RstSent)
            ?? CheckReport("rst_received", qso.RstReceived, previous?.RstReceived);
    }

    private static string? CheckReport(string name, RstReport? report, RstReport? previous)
    {
        if (report is null)
        {
            return null;
        }

        return CheckComponent(name, "readability", report.HasReadability ? report.Readability : null,
                previous is { HasReadability: true } ? previous.Readability : null, 5)
            ?? CheckComponent(name, "strength", report.HasStrength ? report.Strength : null,
                previous is { HasStrength: true } ? previous.Strength : null, 9)
            ?? CheckComponent(name, "tone", report.HasTone ? report.Tone : null,
                previous is { HasTone: true } ? previous.Tone : null, 9);
    }

    private static string? CheckComponent(string name, string field, uint? value, uint? previous, uint maximum) =>
        value != previous && value is { } current && (current == 0 || current > maximum)
            ? $"{name}.{field} must be between 1 and {maximum}."
            : null;

    private static string? CheckSide(QsoRecord qso, QsoRecord? previous, bool receive)
    {
        var (band, hz, khz) = ReadSide(qso, receive);
        if (previous is not null && ReadSide(previous, receive) == (band, hz, khz))
        {
            return null;
        }

        var bandField = receive ? "band_rx" : "band";
        if (!Enum.IsDefined(band))
        {
            return $"{bandField} is invalid.";
        }
        if (hz is null && khz is null)
        {
            return null;
        }

        var prefix = receive ? "frequency_rx" : "frequency";
        var field = hz is null ? $"{prefix}_khz" : $"{prefix}_hz";
        if (hz is null && khz > ulong.MaxValue / 1000)
        {
            return $"{field} is too large.";
        }
        var frequency = hz ?? khz.GetValueOrDefault() * 1000;
        if (frequency == 0)
        {
            return $"{field} must be positive.";
        }
        var mapped = BandRanges.FrequencyHzToBand(frequency);
        return band != Band.Unspecified && mapped != Band.Unspecified && mapped != band
            ? $"{field} does not match {bandField}."
            : null;
    }

#pragma warning disable CS0612 // A legacy QSO can have only a kHz value.
    private static (Band Band, ulong? Hz, ulong? Khz) ReadSide(QsoRecord qso, bool receive) =>
        receive
            ? (qso.BandRx, qso.HasFrequencyRxHz ? qso.FrequencyRxHz : null, qso.HasFrequencyRxKhz ? qso.FrequencyRxKhz : null)
            : (qso.Band, qso.HasFrequencyHz ? qso.FrequencyHz : null, qso.HasFrequencyKhz ? qso.FrequencyKhz : null);
#pragma warning restore CS0612
}
