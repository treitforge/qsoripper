using System;
using System.Threading.Tasks;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Services;

namespace QsoRipper.Gui.ViewModels;

internal delegate Task<QsoConflictResolutionResult?> QsoConflictPresenter(
    QsoRecord original, QsoRecord draft, QsoMergeConflict conflict);

internal static class QsoProtectedUpdate
{
    internal const string UnknownOutcome = "QSO update UNKNOWN. Your edits are still here. Check the current QSO before you retry.";

    public static async Task<MergeQsoUpdateResponse> SaveAsync(
        IEngineClient engine,
        QsoRecord original,
        QsoRecord draft,
        QsoConflictPresenter? presenter)
    {
        if (string.IsNullOrWhiteSpace(original.LocalId)
            || !string.Equals(original.LocalId, draft.LocalId, StringComparison.Ordinal))
        {
            throw new InvalidOperationException("The QSO update has an invalid identity.");
        }
        var response = await engine.MergeQsoUpdateAsync(original, draft);
        while (response.Conflict is { } conflict)
        {
            if (conflict.CurrentQso is null
                || !string.Equals(conflict.CurrentQso.LocalId, original.LocalId, StringComparison.Ordinal))
            {
                throw new InvalidOperationException("The engine returned an invalid QSO conflict.");
            }
            if (presenter is null)
            {
                return response;
            }
            if (conflict.Groups.Count == 0)
            {
                return response;
            }

            QsoConflictResolutionResult? decision;
            try
            {
                decision = await presenter(original.Clone(), draft.Clone(), conflict.Clone());
            }
            catch (ArgumentException)
            {
                throw new InvalidOperationException("The engine returned an invalid QSO conflict.");
            }

            if (decision is null)
            {
                return response;
            }
            if (!decision.CurrentQso.Equals(conflict.CurrentQso))
            {
                throw new InvalidOperationException("The QSO conflict changed before the decision was applied.");
            }

            response = await engine.ResolveQsoUpdateAsync(
                original, draft, decision.CurrentQso, decision.Resolutions);
        }

        if (response.Qso is { } saved
            && !string.Equals(saved.LocalId, original.LocalId, StringComparison.Ordinal))
        {
            throw new InvalidOperationException("The engine returned a different QSO.");
        }

        return response;
    }
}
