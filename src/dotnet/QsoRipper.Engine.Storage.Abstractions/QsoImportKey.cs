using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage;

/// <summary>Index key for an ADIF producer or the original contact fingerprint.</summary>
public readonly record struct QsoImportKey
{
    /// <summary>The engine sets this field from the source contact before local edits.</summary>
    public const string FingerprintField = "APP_QSORIPPER_IMPORT_FINGERPRINT";
    private const string ProducerField = "APP_POTACAT_UUID";
    private const string Producer = "potacat";

    private QsoImportKey(string value, bool external)
    {
        Value = value;
        IsExternal = external;
    }

    /// <summary>The canonical value for storage and lookup.</summary>
    public string Value { get; }
    /// <summary>True for a producer identity.</summary>
    public bool IsExternal { get; }

    /// <summary>Read a producer UUID without changing the ADIF spelling.</summary>
    public static QsoImportKey? External(QsoRecord qso)
    {
        ArgumentNullException.ThrowIfNull(qso);
        if (!qso.ExtraFields.TryGetValue(ProducerField, out var raw) || raw.Length is not (32 or 36)
            || !raw.All(c => char.IsAsciiHexDigit(c) || c == '-')
            || !Guid.TryParseExact(raw, raw.Length == 36 ? "D" : "N", out var uuid) || uuid == Guid.Empty)
        {
            return null;
        }

        return new QsoImportKey($"{Producer}:{uuid:D}", true);
    }

    /// <summary>Read the original contact fingerprint.</summary>
    public static QsoImportKey? Fingerprint(QsoRecord qso)
    {
        ArgumentNullException.ThrowIfNull(qso);
        return qso.ExtraFields.TryGetValue(FingerprintField, out var value) ? new QsoImportKey(value, false) : null;
    }

    /// <summary>Return keys in lookup order.</summary>
    public static IEnumerable<QsoImportKey> Keys(QsoRecord qso)
    {
        if (External(qso) is { } producer)
        {
            yield return producer;
        }
        if (Fingerprint(qso) is { } fingerprint)
        {
            yield return fingerprint;
        }
    }

    /// <summary>Keep original keys when a client replaces the extra fields.</summary>
    public static void RetainOriginal(QsoRecord existing, QsoRecord replacement)
    {
        ArgumentNullException.ThrowIfNull(existing);
        ArgumentNullException.ThrowIfNull(replacement);
        if (existing.ExtraFields.TryGetValue(FingerprintField, out var fingerprint))
        {
            replacement.ExtraFields[FingerprintField] = fingerprint;
        }
        if (External(existing) is not null)
        {
            replacement.ExtraFields[ProducerField] = existing.ExtraFields[ProducerField];
        }
    }
}
