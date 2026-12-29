using System.Buffers;
using QsoRipper.Domain;

namespace QsoRipper.Shared.Validation;

internal static class ActivitySite
{
    private static readonly SearchValues<char> AlphaNumeric = SearchValues.Create("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789");

    /// <summary>A home address cannot establish the location of a portable operation.</summary>
    internal static bool NeedsWorkedLocation(QsoRecord qso)
    {
        ArgumentNullException.ThrowIfNull(qso);
        return qso.WorkedCallsign.Contains('/', StringComparison.Ordinal) || qso.PotaRefs.Count > 0 || qso.HasSotaRef;
    }

    private static bool Token(ReadOnlySpan<char> text, int max) =>
        text.Length > 0 && text.Length <= max && !text.ContainsAnyExcept(AlphaNumeric);

    private static bool Digits(ReadOnlySpan<char> text, int min) =>
        text.Length >= min && text.Length <= 5 && !text.ContainsAnyExceptInRange('0', '9');

    /// <summary>Check an ADIF POTARef, including a possible ISO 3166-2 location.</summary>
    internal static bool IsPark(ReadOnlySpan<char> value)
    {
        int qualifier = value.IndexOf('@');
        if (qualifier >= 0)
        {
            var location = value[(qualifier + 1)..];
            if (location.Length is < 4 or > 6 || !char.IsAsciiLetter(location[0])
                || !char.IsAsciiLetter(location[1]) || location[2] != '-' || !Token(location[3..], 3))
            {
                return false;
            }
            value = value[..qualifier];
        }
        int dash = value.IndexOf('-');
        return dash > 0 && Token(value[..dash], 4) && Digits(value[(dash + 1)..], 4);
    }

    /// <summary>Check an association/region-number code without consulting the catalog.</summary>
    internal static bool IsSummit(ReadOnlySpan<char> value)
    {
        int slash = value.IndexOf('/');
        if (slash < 1 || !Token(value[..slash], 6))
        {
            return false;
        }
        var code = value[(slash + 1)..];
        int dash = code.IndexOf('-');
        return dash > 0 && Token(code[..dash], 5) && Digits(code[(dash + 1)..], 3);
    }
}
