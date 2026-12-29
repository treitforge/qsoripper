using System.Text;
using QsoRipper.Domain;
using QsoRipper.Services;
using QsoRipper.Shared.Validation;

namespace QsoRipper.Shared.Portable;

/// <summary>Translate one keyboard field into the two independent ADIF programs.</summary>
internal static class PortableEntry
{
    internal static string Text(QsoRecord? qso, bool local = false)
    {
        if (qso is null)
        {
            return "";
        }
        var parks = local ? qso.MyPotaRefs : qso.PotaRefs;
        var summit = local ? qso.MySotaRef : qso.SotaRef;
        return string.Join(',', summit.Length == 0 ? parks : parks.Append(summit));
    }

    internal static bool TryParse(string text, out List<string> parks, out string? summit, out string? error)
    {
        parks = [];
        summit = null;
        error = null;
        if (string.IsNullOrWhiteSpace(text))
        {
            return true;
        }

        foreach (var part in text.Split(',', StringSplitOptions.TrimEntries))
        {
            if (part.Length == 0)
            {
                error = "Enter a reference on each side of the comma.";
                return false;
            }
            foreach (var reference in part.Split(' ', StringSplitOptions.RemoveEmptyEntries))
            {
                if (ActivitySite.IsPark(reference))
                {
                    var park = reference.ToUpperInvariant();
                    if (!parks.Contains(park))
                    {
                        parks.Add(park);
                    }
                }
                else if (ActivitySite.IsSummit(reference))
                {
                    if (summit is not null)
                    {
                        error = "Enter only one summit.";
                        return false;
                    }
                    summit = reference.ToUpperInvariant();
                }
                else
                {
                    error = "Enter park or summit references such as US-0001 or W7O/CC-001.";
                    return false;
                }
            }
        }
        return true;
    }

    internal static bool TryApply(QsoRecord qso, string text, bool local, out string? error)
    {
        if (!TryParse(text, out var parks, out var summit, out error))
        {
            return false;
        }
        var target = local ? qso.MyPotaRefs : qso.PotaRefs;
        target.Clear();
        target.AddRange(parks);
        if (local)
        {
            if (summit is null)
            {
                qso.ClearMySotaRef();
            }
            else
            {
                qso.MySotaRef = summit;
            }
        }
        else if (summit is null)
        {
            qso.ClearSotaRef();
        }
        else
        {
            qso.SotaRef = summit;
        }
        return true;
    }

    internal static string? VisitError(ActivityProgram program, int parkCount, bool hasSummit) => program switch
    {
        ActivityProgram.Pota when parkCount is 0 or > 32 => "For POTA, enter 1 to 32 parks. A summit is optional.",
        ActivityProgram.Sota when !hasSummit || parkCount > 32 => "For SOTA, enter one summit. You can add up to 32 parks.",
        ActivityProgram.Pota or ActivityProgram.Sota => null,
        _ => "Select POTA or SOTA.",
    };

    internal static StartActivationRequest Start(ActivityProgram program, string text, string notes, string operationId)
    {
        if (!TryParse(text, out var parks, out var summit, out var error))
        {
            throw new FormatException(error);
        }
        if (VisitError(program, parks.Count, summit is not null) is { } reason)
        {
            throw new FormatException(reason);
        }
        if (notes.Contains('\0', StringComparison.Ordinal) || Encoding.UTF8.GetByteCount(notes) > 4096)
        {
            throw new FormatException("Use at most 4,096 UTF-8 bytes of notes without NUL.");
        }
        if (!Guid.TryParseExact(operationId, "D", out var id) || id == Guid.Empty)
        {
            throw new FormatException("Use a nonzero UUID with hyphens for the operation ID.");
        }
        var request = new StartActivationRequest { Program = program, Notes = notes, OperationId = id.ToString("D") };
        if (program == ActivityProgram.Sota)
        {
            request.References.Add(summit!);
        }
        request.References.AddRange(parks);
        if (program == ActivityProgram.Pota && summit is not null)
        {
            request.References.Add(summit);
        }
        return request;
    }

    internal static string ProgramLabel(ActivationSession session) =>
        session.References.Any(r => ActivitySite.IsPark(r)) && session.References.Any(r => ActivitySite.IsSummit(r))
            ? "POTA+SOTA" : session.Program == ActivityProgram.Pota ? "POTA" : "SOTA";
}
