using QsoRipper.Domain;

namespace QsoRipper.Shared.Validation;

internal static class LookupValidation
{
    // Never display a provider's raw diagnostic. It can include sensitive details.
    internal static string FailureText(LookupResult result) =>
        result.State == LookupState.Error && result.ErrorMessage == "QRZ XML lookup is disabled (no credentials configured)."
            ? "QRZ callsign lookup is disabled." : "Lookup error";

    // An alias can resolve to a different primary callsign. Prefer the echoed query.
    internal static bool MatchesQuery(LookupResult result, string requested)
    {
        if (!string.IsNullOrWhiteSpace(result.QueriedCallsign))
        {
            return SameCall(result.QueriedCallsign, requested);
        }

        return result.State != LookupState.Found
            || (result.Record is { } record && MatchesRecord(record, requested));
    }

    internal static bool MatchesRecord(CallsignRecord record, string requested) =>
        SameCall(record.Callsign, requested)
        || SameCall(record.CrossRef, requested)
        || record.Aliases.Any(alias => SameCall(alias, requested));

    private static bool SameCall(string value, string requested) =>
        !string.IsNullOrWhiteSpace(requested)
        && string.Equals(value.Trim(), requested.Trim(), StringComparison.OrdinalIgnoreCase);
}
