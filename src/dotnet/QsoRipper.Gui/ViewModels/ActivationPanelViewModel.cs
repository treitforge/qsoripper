using System.Collections.ObjectModel;
using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Services;
using QsoRipper.Shared.Portable;

namespace QsoRipper.Gui.ViewModels;

internal sealed record VisitItem(ActivationSession Session)
{
    public string Heading => ActivationPanelViewModel.Heading(Session);
    public string Subtitle => $"{Session.StartedAt?.ToDateTime():yyyy-MM-dd HH:mm} UTC  {Session.StationSnapshot?.StationCallsign}  {Session.StationSnapshot?.ActivityLocation?.DisplayName}";
}

internal sealed partial class ActivationPanelViewModel(IActivityClient client, QsoLoggerViewModel logger, FullQsoCardViewModel? card)
    : ObservableObject, IDisposable
{
    private const uint PageSize = 50;
    private readonly CancellationTokenSource _lifetime = new();
    private uint _offset;
    private int _detailVersion;
    private int _catalogVersion;
    private StartActivationRequest? _uncertainStart;
    private SetQsoActivationRequest? _pendingLink;
    private string _otherReferences = "";

    public ObservableCollection<VisitItem> Visits { get; } = [];
    public ObservableCollection<ActivityLocation> Matches { get; } = [];
    public SiteHint ReferenceHint { get; } = new();

    [ObservableProperty] private int _programIndex;
    [ObservableProperty] private string _query = "";
    [ObservableProperty] private string _references = "";
    [ObservableProperty] private string _notes = "";
    [ObservableProperty] private string _catalog = "Checking local catalog...";
    [ObservableProperty] private string _message = "";
    [ObservableProperty] private string _detail = "";
    [ObservableProperty] private bool _busy;
    [ObservableProperty] private bool _hasNext;
    [ObservableProperty] private bool _hasPrevious;
    [ObservableProperty] private bool _refreshingCatalog;
    [ObservableProperty] private ActivityLocation? _selectedSite;
    [ObservableProperty] private VisitItem? _selectedVisit;
    [ObservableProperty] private string _confirmation = "";
    [ObservableProperty] private string _activeSummary = "Checking activation...";
    [ObservableProperty] private string _activeLocation = "";
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasActive))]
    private ActivationSession? _active;

    public bool HasActive => Active is not null;
    public bool EditingContact => card?.IsEditingExisting == true;
    public string ContactLabel => EditingContact ? $"{card!.WorkedCallsign}   {card.ActivationLabel}" : "";
    public string ReferencePrompt => ProgramIndex == 0 ? "US-0001,US-0002 (optional summit)" : "W7O/CC-001 (optional parks)";
    public bool HasConfirmation => Confirmation.Length > 0;
    public bool CanResume => !HasActive && SelectedVisit?.Session.Status == ActivationStatus.Closed;
    public bool CanDetach => card?.ActivityContact?.HasActivationSessionId == true;
    public bool CanAssign => EditingContact && SelectedVisit is not null && card?.ActivityContact?.ActivationSessionId != SelectedVisit.Session.SessionId;
    public bool CanExport => SelectedVisit is not null;
    public bool HasSite => SelectedSite is not null;
    public bool UseWorkedRequested { get; private set; }
    public event EventHandler? SiteAccepted;
    public event EventHandler? ContextChanged;
    private ActivityProgram Program => ProgramIndex == 0 ? ActivityProgram.Pota : ActivityProgram.Sota;
    private CancellationToken Token => _lifetime.Token;

    internal static string Heading(ActivationSession session) =>
        $"{(session.Status == ActivationStatus.Active ? "Active" : "Stopped")}  {PortableEntry.ProgramLabel(session)}  {string.Join(',', session.References)}";

    internal static string Summary(ActivationSession visit, ulong? count, DateTime now, bool compact = false)
    {
        var elapsed = (visit.EndedAt?.ToDateTime() ?? now) - (visit.StartedAt?.ToDateTime() ?? now);
        if (elapsed < TimeSpan.Zero)
        { elapsed = TimeSpan.Zero; }
        var total = count?.ToString(CultureInfo.InvariantCulture) ?? "?";
        var heading = compact && visit.References.Count > 2
            ? $"Active  {PortableEntry.ProgramLabel(visit)}  {visit.References[0]} +{visit.References.Count - 1}" : Heading(visit);
        return $"{heading}   {(int)elapsed.TotalHours:00}:{elapsed.Minutes:00}   {total} {(count == 1 ? "QSO" : "QSOs")}";
    }

    internal static string Location(ActivationSession session)
    {
        var site = session.StationSnapshot?.ActivityLocation;
        return site is null || string.IsNullOrWhiteSpace(site.DisplayName)
            ? "Reference only. Location unknown." : $"{site.DisplayName}  {site.Region}  {site.Grid}".Trim();
    }

    partial void OnActiveChanged(ActivationSession? value) => OnPropertyChanged(nameof(CanResume));
    partial void OnSelectedSiteChanged(ActivityLocation? value) => OnPropertyChanged(nameof(HasSite));
    partial void OnConfirmationChanged(string value) => OnPropertyChanged(nameof(HasConfirmation));
    partial void OnReferencesChanged(string value) => ReferenceHint.UpdateVisit(value, client, Program);

    partial void OnQueryChanged(string value)
    {
        SelectedSite = null;
        Matches.Clear();
    }

    partial void OnProgramIndexChanged(int value)
    {
        (References, _otherReferences) = (_otherReferences, References);
        ReferenceHint.UpdateVisit(References, client, Program);
        OnPropertyChanged(nameof(ReferencePrompt));
        SelectedSite = null;
        Matches.Clear();
        _ = LoadCatalogAsync(false);
    }

    partial void OnSelectedVisitChanged(VisitItem? value)
    {
        CancelLink();
        OnPropertyChanged(nameof(CanResume));
        OnPropertyChanged(nameof(CanExport));
        OnPropertyChanged(nameof(CanAssign));
        Detail = "";
        var version = ++_detailVersion;
        if (value is not null)
        { _ = LoadDetailsAsync(value.Session, version); }
    }

    private async Task LoadDetailsAsync(ActivationSession session, int version)
    {
        var info = $"{Location(session)}\n{session.SessionId}";
        if (!string.IsNullOrWhiteSpace(session.Notes))
        { info += $"\n{session.Notes}"; }
        Detail = info;
        try
        {
            var result = await client.GetAsync(session.SessionId, Token);
            if (version == _detailVersion)
            { Detail = $"{Summary(result.Session, result.HasQsoCount ? result.QsoCount : null, DateTime.UtcNow)}\n{info}"; }
        }
        catch (Exception ex) when (Recoverable(ex))
        {
            if (version == _detailVersion)
            { Detail = $"Details unavailable. Press F5 to retry.\n{info}"; }
        }
    }

    [RelayCommand]
    private Task RefreshCatalogAsync() => LoadCatalogAsync(true);

    internal static string CatalogText(ActivityCatalogStatus status)
    {
        if (status.Refreshing)
        { return "Updating catalog. Exact references work offline."; }
        if (status.LocationCount == 0)
        {
            return status.HasLastError ? "Update failed. Enter a reference offline."
                : "No local data. Enter a reference offline.";
        }
        return $"{status.LocationCount:N0} sites   {(status.Stale ? "Stale" : "Cached")}" +
            (status.HasLastError ? "   Last update failed" : "");
    }

    private async Task LoadCatalogAsync(bool refresh)
    {
        var version = ++_catalogVersion;
        RefreshingCatalog = refresh;
        Catalog = refresh ? "Refreshing. You can keep logging." : "Checking local catalog...";
        try
        {
            var status = await client.CatalogAsync(Program, refresh, Token);
            if (_catalogVersion != version)
            { return; }
            Catalog = CatalogText(status);
            if (refresh)
            { ReferenceHint.UpdateVisit(References, client, Program); }
            if (refresh && !Busy && !string.IsNullOrWhiteSpace(Query))
            { await SearchAsync(); }
        }
        catch (Exception ex) when (Recoverable(ex))
        {
            if (version == _catalogVersion)
            { Catalog = "Catalog unavailable. Enter a reference offline."; }
        }
        finally
        {
            if (version == _catalogVersion)
            { RefreshingCatalog = false; }
        }
    }

    private static bool Recoverable(Exception ex) => ex is RpcException or InvalidOperationException or OperationCanceledException;

    private async Task RunAsync(Func<Task> action)
    {
        if (Busy || _lifetime.IsCancellationRequested)
        { return; }
        Busy = true;
        Message = "";
        CancelLink();
        try
        { await action(); }
        catch (Exception ex) when (Recoverable(ex) || ex is FormatException or IOException or UnauthorizedAccessException or InvalidDataException)
        {
            Message = ex switch
            {
                FormatException => ex.Message,
                RpcException { StatusCode: StatusCode.Unimplemented } => "This engine does not support activations.",
                RpcException { StatusCode: StatusCode.AlreadyExists } => "A visit or start ID is already in use. Check the active visit with F5.",
                RpcException { StatusCode: StatusCode.Aborted } => "The record changed. Reopen the QSO or press F5 before retrying.",
                RpcException { StatusCode: StatusCode.FailedPrecondition } => "Check the station profile, contact, and local references.",
                RpcException { StatusCode: StatusCode.InvalidArgument } => "Check the references and station settings.",
                IOException or UnauthorizedAccessException or InvalidDataException => "Export failed. Choose a new file in a writable folder.",
                _ => "Could not confirm the result. Press F5 to check the engine before retrying.",
            };
        }
        finally
        { Busy = false; }
    }

    public Task OpenAsync()
    {
        _ = LoadCatalogAsync(false);
        return RefreshAsync();
    }

    [RelayCommand]
    private Task RefreshAsync() => RunAsync(() => ReloadAsync(_offset));

    private async Task ReloadAsync(uint offset, string? selectId = null)
    {
        selectId ??= SelectedVisit?.Session.SessionId ?? card?.ActivityContact?.ActivationSessionId;
        var state = await client.ActiveAsync(Token);
        Active = state.Session;
        ActiveSummary = state.Session is null ? "No active visit" : Summary(state.Session, state.HasQsoCount ? state.QsoCount : null, DateTime.UtcNow);
        ActiveLocation = state.Session is null ? "Start a visit to apply local references to each new QSO."
            : $"{Location(state.Session)}   Stop this visit before starting another.";
        var page = await client.ListAsync(offset, PageSize + 1, Token);
        _offset = offset;
        HasPrevious = offset != 0;
        HasNext = page.Sessions.Count > PageSize;
        // A contact can change the count without changing the session record.
        SelectedVisit = null;
        Visits.Clear();
        foreach (var visit in page.Sessions.Take((int)PageSize))
        { Visits.Add(new(visit)); }
        SelectedVisit = Visits.FirstOrDefault(v => v.Session.SessionId == selectId)
            ?? Visits.FirstOrDefault(v => v.Session.SessionId == Active?.SessionId)
            ?? Visits.FirstOrDefault();
    }

    [RelayCommand]
    private Task NextAsync() => HasNext ? RunAsync(() => ReloadAsync(_offset + PageSize)) : Task.CompletedTask;

    [RelayCommand]
    private Task PreviousAsync() => HasPrevious ? RunAsync(() => ReloadAsync(_offset - PageSize)) : Task.CompletedTask;

    [RelayCommand]
    private Task SearchAsync() => RunAsync(async () =>
    {
        SelectedSite = null;
        Matches.Clear();
        if (string.IsNullOrWhiteSpace(Query))
        { Message = "Enter part of a reference or name."; return; }
        var program = Program;
        var query = Query.Trim();
        var results = await client.SearchAsync(program, query, Token);
        if (program != Program || query != Query.Trim())
        { return; }
        foreach (var result in results.Locations)
        { Matches.Add(result); }
        SelectedSite = Matches.FirstOrDefault();
        if (SelectedSite is null)
        { Message = "No local matches. You can still start with an exact reference."; }
    });

    [RelayCommand]
    private void UseLocal()
    {
        if (SelectedSite is not { } selected)
        { return; }
        if (Program == ActivityProgram.Sota)
        {
            References = PortableEntry.TryParse(References, out var parks, out _, out _)
                ? string.Join(',', parks.Prepend(selected.Reference)) : selected.Reference;
        }
        else
        {
            References = string.IsNullOrWhiteSpace(References) ? selected.Reference
                : string.Join(',', References.Split(',', StringSplitOptions.TrimEntries).Append(selected.Reference).Distinct(StringComparer.OrdinalIgnoreCase));
        }
    }

    [RelayCommand]
    private void UseWorked()
    {
        if (SelectedSite is not { } selected)
        { return; }
        string current = card?.WorkedSites ?? logger.WorkedSites;
        string next = string.IsNullOrWhiteSpace(current) ? selected.Reference : $"{current},{selected.Reference}";
        var candidate = new QsoRecord();
        if (!PortableEntry.TryApply(candidate, next, false, out var error))
        { Message = error!; return; }
        if (card is null)
        { logger.WorkedSites = PortableEntry.Text(candidate); }
        else
        { card.WorkedSites = PortableEntry.Text(candidate); }
        UseWorkedRequested = true;
        SiteAccepted?.Invoke(this, EventArgs.Empty);
    }

    [RelayCommand]
    private Task StartAsync() => RunAsync(async () =>
    {
        if (HasActive)
        { Message = "Stop the active visit first."; return; }
        var start = PortableEntry.Start(Program, References, Notes, _uncertainStart?.OperationId ?? Guid.NewGuid().ToString("D"));
        if (_uncertainStart is not null && !_uncertainStart.Equals(start))
        { start.OperationId = Guid.NewGuid().ToString("D"); }
        _uncertainStart = start;
        var session = await client.StartAsync(start, Token);
        _uncertainStart = null;
        References = "";
        Notes = "";
        await ChangedAsync(session);
    });

    [RelayCommand]
    private Task StopAsync() => Active is { } active ? RunAsync(async () =>
        await ChangedAsync(await client.TransitionAsync(active, false, Token))) : Task.CompletedTask;

    [RelayCommand]
    private Task ResumeAsync() => CanResume && SelectedVisit is { } visit ? RunAsync(async () =>
        await ChangedAsync(await client.TransitionAsync(visit.Session, true, Token))) : Task.CompletedTask;

    private async Task ChangedAsync(ActivationSession session)
    {
        ContextChanged?.Invoke(this, EventArgs.Empty);
        await ReloadAsync(0, session.SessionId);
        Message = Heading(session);
    }

    internal Task ExportAsync(string path) => SelectedVisit is { } visit ? RunAsync(async () =>
    {
        await client.ExportAsync(visit.Session.SessionId, path, Token);
        Message = $"Saved {Path.GetFileName(path)}. No upload started.";
    }) : Task.CompletedTask;

    [RelayCommand]
    private void PrepareLink(string action)
    {
        if (card?.ActivityContact is not { } contact || (action == "assign" && SelectedVisit is null))
        { return; }
        if (card.HasLocalSiteEdits || card.WorkedCallsign != contact.WorkedCallsign)
        { Message = "Save your local reference or callsign edits before changing the link."; return; }
        var request = new SetQsoActivationRequest { LocalId = contact.LocalId };
        if (contact.HasActivationSessionId)
        { request.ExpectedSessionId = contact.ActivationSessionId; }
        if (action == "assign" && SelectedVisit is { } target)
        {
            request.SessionId = target.Session.SessionId;
            request.ReplaceLocalReferences = true;
            Confirmation = $"Assign {contact.WorkedCallsign} to {string.Join(',', target.Session.References)}? Replace local references for the listed programs. The original station snapshot stays unchanged.";
        }
        else
        { Confirmation = $"Detach {contact.WorkedCallsign}? Keep its local references."; }
        _pendingLink = request;
    }

    [RelayCommand]
    private void CancelLink()
    {
        _pendingLink = null;
        Confirmation = "";
    }

    [RelayCommand]
    private Task ConfirmLinkAsync() => _pendingLink is { } request ? RunAsync(async () =>
    {
        var result = await client.AssignAsync(request, Token);
        card!.ApplyAssignment(result);
        OnPropertyChanged(nameof(CanAssign));
        OnPropertyChanged(nameof(CanDetach));
        OnPropertyChanged(nameof(ContactLabel));
        ContextChanged?.Invoke(this, EventArgs.Empty);
        await ReloadAsync(_offset);
        Message = request.HasSessionId ? "Contact assigned." : "Contact detached.";
    }) : Task.CompletedTask;

    public void Dispose()
    {
        _lifetime.Cancel();
        _lifetime.Dispose();
    }
}
