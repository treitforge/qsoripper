using System.Buffers;
using Google.Protobuf.Collections;

namespace QsoRipper.Domain;

/// <summary>Portable activity fields shared by the engines, storage, and ADIF adapters.</summary>
public static class ActivityReferences
{
    private static readonly char[] Padding = [' ', '\t', '\r', '\n', '\f'];
    private static readonly SearchValues<char> AlphaNumeric = SearchValues.Create("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789");

    private static bool Token(ReadOnlySpan<char> text, int max) =>
        text.Length > 0 && text.Length <= max && !text.ContainsAnyExcept(AlphaNumeric);

    private static bool Digits(ReadOnlySpan<char> text, int min) =>
        text.Length >= min && text.Length <= 5 && !text.ContainsAnyExceptInRange('0', '9');

    /// <summary>Check an ADIF POTARef, including a possible ISO 3166-2 location.</summary>
    public static bool IsPark(ReadOnlySpan<char> value)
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
    public static bool IsSummit(ReadOnlySpan<char> value)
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

    private static string Canonical(string value) =>
        System.Text.Ascii.IsValid(value) ? value.Trim(Padding).ToUpperInvariant() : value;

    private static void NormalizeParks(RepeatedField<string> parks)
    {
        if (parks.Count == 0)
        {
            return;
        }
        if (parks.Count == 1)
        {
            parks[0] = Canonical(parks[0]);
            return;
        }
        var seen = new HashSet<string>(StringComparer.Ordinal);
        int output = 0;
        for (int i = 0; i < parks.Count; i++)
        {
            string park = Canonical(parks[i]);
            if (seen.Add(park))
            {
                parks[output++] = park;
            }
        }
        while (output < parks.Count)
        {
            parks.RemoveAt(parks.Count - 1);
        }
    }

    private static bool PromoteParks(string value, RepeatedField<string> parks)
    {
        // Keep malformed source data even when a dedicated field wins on export.
        var items = value.Split(',');
        if (!items.All(item => IsPark(item.AsSpan().Trim(Padding))))
        {
            return false;
        }
        if (parks.Count == 0)
        {
            parks.AddRange(items);
        }
        return true;
    }

    private static bool Promote(QsoRecord qso, string key, string value)
    {
        if (key.Equals("MY_POTA_REF", StringComparison.OrdinalIgnoreCase))
        {
            return PromoteParks(value, qso.MyPotaRefs);
        }
        if (key.Equals("POTA_REF", StringComparison.OrdinalIgnoreCase))
        {
            return PromoteParks(value, qso.PotaRefs);
        }
        if (!IsSummit(value.AsSpan().Trim(Padding)))
        {
            return false;
        }
        if (key.Equals("MY_SOTA_REF", StringComparison.OrdinalIgnoreCase))
        {
            if (!qso.HasMySotaRef)
            {
                qso.MySotaRef = value;
            }
        }
        else if (!qso.HasSotaRef)
        {
            qso.SotaRef = value;
        }
        return true;
    }

    private static bool ActivityKey(string key) =>
        key.Equals("MY_POTA_REF", StringComparison.OrdinalIgnoreCase) || key.Equals("POTA_REF", StringComparison.OrdinalIgnoreCase)
        || key.Equals("MY_SOTA_REF", StringComparison.OrdinalIgnoreCase) || key.Equals("SOTA_REF", StringComparison.OrdinalIgnoreCase);

    /// <summary>Upgrade legacy references without changing unrelated overflow fields.</summary>
    public static void Normalize(QsoRecord qso)
    {
        ArgumentNullException.ThrowIfNull(qso);
        List<string>? keys = null;
        foreach (string key in qso.ExtraFields.Keys)
        {
            if (ActivityKey(key))
            {
                (keys ??= []).Add(key);
            }
        }
        if (keys is not null)
        {
            // A protobuf map can contain several spellings of one ADIF tag.
            keys.Sort(StringComparer.Ordinal);
            foreach (string key in keys)
            {
                if (Promote(qso, key, qso.ExtraFields[key]))
                {
                    qso.ExtraFields.Remove(key);
                }
            }
        }
        NormalizeParks(qso.MyPotaRefs);
        NormalizeParks(qso.PotaRefs);
        if (qso.HasMySotaRef)
        {
            qso.MySotaRef = Canonical(qso.MySotaRef);
        }
        if (qso.HasSotaRef)
        {
            qso.SotaRef = Canonical(qso.SotaRef);
        }
    }

    /// <summary>Return a field-specific error for invalid dedicated API values.</summary>
    public static string? ValidationError(QsoRecord qso)
    {
        ArgumentNullException.ThrowIfNull(qso);
        if (qso.MyPotaRefs.Any(p => !IsPark(p)))
        {
            return "my_pota_refs contains an invalid park reference.";
        }
        if (qso.PotaRefs.Any(p => !IsPark(p)))
        {
            return "pota_refs contains an invalid park reference.";
        }
        if (qso.HasMySotaRef && !IsSummit(qso.MySotaRef))
        {
            return "my_sota_ref is invalid.";
        }
        return qso.HasSotaRef && !IsSummit(qso.SotaRef) ? "sota_ref is invalid." : null;
    }

    /// <summary>Emit each dedicated field once, even if the source still has a legacy copy.</summary>
    public static IEnumerable<KeyValuePair<string, string>> Fields(QsoRecord qso)
    {
        ArgumentNullException.ThrowIfNull(qso);
        if (qso.MyPotaRefs.Count != 0)
        {
            yield return new("MY_POTA_REF", string.Join(',', qso.MyPotaRefs));
        }
        if (qso.PotaRefs.Count != 0)
        {
            yield return new("POTA_REF", string.Join(',', qso.PotaRefs));
        }
        if (qso.HasMySotaRef)
        {
            yield return new("MY_SOTA_REF", qso.MySotaRef);
        }
        if (qso.HasSotaRef)
        {
            yield return new("SOTA_REF", qso.SotaRef);
        }
    }

    /// <summary>Export the dedicated value or the first legacy spelling in ordinal order.</summary>
    public static bool Overrides(QsoRecord qso, string key)
    {
        ArgumentNullException.ThrowIfNull(qso);
        ArgumentNullException.ThrowIfNull(key);
        return (qso.MyPotaRefs.Count > 0 && string.Equals(key, "MY_POTA_REF", StringComparison.OrdinalIgnoreCase))
            || (qso.PotaRefs.Count > 0 && string.Equals(key, "POTA_REF", StringComparison.OrdinalIgnoreCase))
            || (qso.HasMySotaRef && string.Equals(key, "MY_SOTA_REF", StringComparison.OrdinalIgnoreCase))
            || (qso.HasSotaRef && string.Equals(key, "SOTA_REF", StringComparison.OrdinalIgnoreCase))
            || (ActivityKey(key) && qso.ExtraFields.Keys.Any(other =>
                string.CompareOrdinal(other, key) < 0 && other.Equals(key, StringComparison.OrdinalIgnoreCase)));
    }
}
