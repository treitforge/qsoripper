using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using QsoRipper.Domain;
using QsoRipper.Shared.Portable;

namespace QsoRipper.Gui.ViewModels;

internal sealed partial class FullQsoCardViewModel
{
    [ObservableProperty]
    private string _workedSites = "";

    [ObservableProperty]
    private string _localSites = "";

    public SiteHint WorkedSiteHint { get; } = new();
    public SiteHint LocalSiteHint { get; } = new();

    public string ActivationLabel => _sourceQso is { HasActivationSessionId: true } source
        ? $"Visit {source.ActivationSessionId}" : IsEditingExisting ? "No linked visit" : "Active site applies on save";

    internal QsoRecord? ActivityContact => _sourceQso?.Clone();
    internal bool HasLocalSiteEdits => LocalSites != PortableEntry.Text(_sourceQso, true);

    internal event EventHandler? ActivationsRequested;

    [RelayCommand]
    private void OpenActivations() => ActivationsRequested?.Invoke(this, EventArgs.Empty);

    partial void OnLocalSitesChanged(string value) => LocalSiteHint.Update(value, _engine);

    partial void OnWorkedSitesChanged(string value)
    {
        WorkedSiteHint.Update(value, _engine);
        if (string.IsNullOrWhiteSpace(value) || !_lookupOwnedFields.Remove(nameof(WorkedGrid), out var grid))
        {
            return;
        }
        // A portable reference invalidates a suggested home grid, never an operator edit.
        _applyingLookup = true;
        try
        { grid.Apply(grid.Previous); }
        finally
        { _applyingLookup = false; }
    }

    internal void ApplyAssignment(QsoRecord updated)
    {
        if (_sourceQso?.LocalId != updated.LocalId)
        { return; }
        // Do not advance the merge base for any unrelated fields that another client can edit.
        CopyLink(updated, _sourceQso);
        if (_nextMergeBase is not null)
        { CopyLink(updated, _nextMergeBase); }
        LocalSites = PortableEntry.Text(updated, true);
        OnPropertyChanged(nameof(ActivationLabel));
        Saved?.Invoke(this, EventArgs.Empty);
    }

    private static void CopyLink(QsoRecord updated, QsoRecord target)
    {
        if (updated.HasActivationSessionId)
        { target.ActivationSessionId = updated.ActivationSessionId; }
        else
        { target.ClearActivationSessionId(); }
        target.MyPotaRefs.Clear();
        target.MyPotaRefs.AddRange(updated.MyPotaRefs);
        if (updated.HasMySotaRef)
        { target.MySotaRef = updated.MySotaRef; }
        else
        { target.ClearMySotaRef(); }
    }
}
