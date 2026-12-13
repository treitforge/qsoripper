using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Google.Protobuf.Collections;
using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.Utilities;
using QsoRipper.Shared.Formatting;

namespace QsoRipper.Gui.ViewModels;

internal sealed partial class FullQsoCardViewModel : ObservableObject, IDisposable
{
    private static readonly string[] TimestampFormats =
    [
        "yyyy-MM-dd HH:mm",
        "yyyy-MM-dd HH:mm:ss",
        "yy-MM-dd HH:mm",
        "yyyy-MM-ddTHH:mm",
        "yyyy-MM-ddTHH:mm:ss",
        "yyyy-MM-ddTHH:mm:ssZ",
        "yyyy-MM-ddTHH:mm:ss.fffZ",
        "yyyy-MM-dd",
        "o"
    ];

    private static readonly string[] BandLabels = System.Enum.GetValues<Band>()
        .Where(static value => value != Band.Unspecified)
        .Select(ProtoEnumDisplay.ForBand)
        .ToArray();

    private static readonly string[] ModeLabels = System.Enum.GetValues<Mode>()
        .Where(static value => value != Mode.Unspecified)
        .Select(ProtoEnumDisplay.ForMode)
        .ToArray();

    private static readonly string[] QslStatusLabels = ["-", "No", "Yes", "Requested", "Queued", "Ignore"];
    private const string SectionHintText = "Ctrl+Tab / Ctrl+Shift+Tab or Alt+1..7 to switch sections";

    private readonly IEngineClient _engine;
    private readonly QsoLoggerViewModel? _logger;
    private readonly QsoRecord? _sourceQso;
    private string _lastAutoWorkedOperatorCallsign = string.Empty;
    private CancellationTokenSource? _lookupCts;
    private CallsignRecord? _lastLookupRecord;
    private readonly HashSet<string> _lookupOwnedFields = new(StringComparer.Ordinal);
    private readonly HashSet<string> _lookupManualFields = new(StringComparer.Ordinal);
    private bool _applyingLookup;
    private bool _initialized;
    private string _lookupCallsign = string.Empty;
    private long _lookupGeneration;

    private FullQsoCardViewModel(IEngineClient engine, QsoLoggerViewModel? logger, QsoRecord? sourceQso, StationProfile? activeStationProfile)
    {
        _engine = engine;
        _logger = logger;
        _sourceQso = sourceQso?.Clone();

        if (_sourceQso is not null)
        {
            SeedFromQso(_sourceQso);
            InitializeStationTabState();
            _initialized = true;
            return;
        }

        SeedFromLogger(logger ?? throw new ArgumentNullException(nameof(logger)));
        SeedFromStationProfile(activeStationProfile);
        InitializeStationTabState();
        _initialized = true;
    }

    public static FullQsoCardViewModel ForNew(IEngineClient engine, QsoLoggerViewModel logger, StationProfile? activeStationProfile = null) =>
        new(engine, logger, null, activeStationProfile);

    public static FullQsoCardViewModel ForEdit(IEngineClient engine, QsoRecord qso) =>
        new(engine, null, qso, null);

    public IReadOnlyList<string> BandOptions { get; } = BandLabels;
    public IReadOnlyList<string> ModeOptions { get; } = ModeLabels;
    public IReadOnlyList<string> QslStatusOptions { get; } = QslStatusLabels;

    public bool IsEditingExisting => _sourceQso is not null;
    public string CardTitle => IsEditingExisting ? "QSO Card - Edit" : "QSO Card - New";
    public string CardSubtitle => IsEditingExisting
        ? "Editing the selected QSO. Ctrl+Enter saves, Esc closes."
        : "Advanced entry for a new QSO. Ctrl+Enter / F10 logs, Esc closes.";
    public string SaveButtonText => IsEditingExisting ? "Save Changes" : "Log QSO";
    public string ModeBadgeText => IsEditingExisting ? "Edit Existing" : "New Contact";
    public string SectionHint { get; } = SectionHintText;
    internal TimeSpan LookupDebounceDelay { get; set; } = TimeSpan.FromMilliseconds(800);

    [ObservableProperty]
    private int _selectedTabIndex;

    [ObservableProperty]
    private bool _isSaving;

    [ObservableProperty]
    private string _statusText = string.Empty;

    [ObservableProperty]
    private bool _isLookingUp;

    [ObservableProperty]
    private string _lookupStatusText = string.Empty;

    [ObservableProperty]
    private string _workedCallsign = string.Empty;

    [ObservableProperty]
    private string _stationCallsign = string.Empty;

    [ObservableProperty]
    private string _utcStartText = string.Empty;

    [ObservableProperty]
    private string _utcEndText = string.Empty;

    [ObservableProperty]
    private string _selectedBand = BandLabels.FirstOrDefault() ?? string.Empty;

    [ObservableProperty]
    private string _selectedMode = ModeLabels.FirstOrDefault() ?? string.Empty;

    [ObservableProperty]
    private string _submode = string.Empty;

    [ObservableProperty]
    private string _frequencyMhz = string.Empty;

    [ObservableProperty]
    private string _rstSent = string.Empty;

    [ObservableProperty]
    private string _rstReceived = string.Empty;

    [ObservableProperty]
    private string _txPower = string.Empty;

    [ObservableProperty]
    private string _workedOperatorCallsign = string.Empty;

    [ObservableProperty]
    private string _workedOperatorName = string.Empty;

    [ObservableProperty]
    private string _workedGrid = string.Empty;

    [ObservableProperty]
    private string _workedCountry = string.Empty;

    [ObservableProperty]
    private string _workedDxcc = string.Empty;

    [ObservableProperty]
    private string _workedState = string.Empty;

    [ObservableProperty]
    private string _workedCqZone = string.Empty;

    [ObservableProperty]
    private string _workedItuZone = string.Empty;

    [ObservableProperty]
    private string _workedCounty = string.Empty;

    [ObservableProperty]
    private string _workedIota = string.Empty;

    [ObservableProperty]
    private string _workedContinent = string.Empty;

    [ObservableProperty]
    private string _workedArrlSection = string.Empty;

    [ObservableProperty]
    private string _skcc = string.Empty;

    [ObservableProperty]
    private string _selectedQslSentStatus = QslStatusLabels[0];

    [ObservableProperty]
    private string _selectedQslReceivedStatus = QslStatusLabels[0];

    [ObservableProperty]
    private bool? _lotwSent;

    [ObservableProperty]
    private bool? _lotwReceived;

    [ObservableProperty]
    private bool? _eqslSent;

    [ObservableProperty]
    private bool? _eqslReceived;

    [ObservableProperty]
    private string _qslSentDateText = string.Empty;

    [ObservableProperty]
    private string _qslReceivedDateText = string.Empty;

    [ObservableProperty]
    private string _qrzLogId = string.Empty;

    [ObservableProperty]
    private string _qrzBookId = string.Empty;

    [ObservableProperty]
    private string _contestId = string.Empty;

    [ObservableProperty]
    private string _serialSent = string.Empty;

    [ObservableProperty]
    private string _serialReceived = string.Empty;

    [ObservableProperty]
    private string _exchangeSent = string.Empty;

    [ObservableProperty]
    private string _exchangeReceived = string.Empty;

    [ObservableProperty]
    private string _propMode = string.Empty;

    [ObservableProperty]
    private string _satName = string.Empty;

    [ObservableProperty]
    private string _satMode = string.Empty;

    [ObservableProperty]
    private string _notes = string.Empty;

    [ObservableProperty]
    private string _comment = string.Empty;

    [ObservableProperty]
    private string _cwDecodeRxWpmText = string.Empty;

    [ObservableProperty]
    private string _cwDecodeTranscript = string.Empty;

    [ObservableProperty]
    private string _snapshotProfileName = string.Empty;

    [ObservableProperty]
    private string _snapshotStationCallsign = string.Empty;

    [ObservableProperty]
    private string _snapshotOperatorCallsign = string.Empty;

    [ObservableProperty]
    private string _snapshotOperatorName = string.Empty;

    [ObservableProperty]
    private string _snapshotGrid = string.Empty;

    [ObservableProperty]
    private string _snapshotCounty = string.Empty;

    [ObservableProperty]
    private string _snapshotState = string.Empty;

    [ObservableProperty]
    private string _snapshotCountry = string.Empty;

    [ObservableProperty]
    private string _snapshotDxcc = string.Empty;

    [ObservableProperty]
    private string _snapshotCqZone = string.Empty;

    [ObservableProperty]
    private string _snapshotItuZone = string.Empty;

    [ObservableProperty]
    private string _snapshotLatitude = string.Empty;

    [ObservableProperty]
    private string _snapshotLongitude = string.Empty;

    [ObservableProperty]
    private string _snapshotArrlSection = string.Empty;

    [ObservableProperty]
    private bool _showAdvancedStationFields;

    [ObservableProperty]
    private string _localId = string.Empty;

    [ObservableProperty]
    private string _syncStatusText = "Local";

    [ObservableProperty]
    private string _createdAtText = string.Empty;

    [ObservableProperty]
    private string _updatedAtText = string.Empty;

    [ObservableProperty]
    private string _extraFieldsText = string.Empty;

    public event EventHandler? CloseRequested;
    public event EventHandler? Saved;

    partial void OnWorkedCallsignChanged(string value)
    {
        var normalized = NormalizeToken(value, uppercase: true);
        if (!string.Equals(value, normalized, StringComparison.Ordinal))
        {
            WorkedCallsign = normalized;
            return;
        }

        if (!_initialized)
        {
            return;
        }

        PrepareForLookup(normalized);

        if (!_lookupManualFields.Contains(nameof(WorkedOperatorCallsign))
            && (string.IsNullOrWhiteSpace(WorkedOperatorCallsign)
            || string.Equals(WorkedOperatorCallsign, _lastAutoWorkedOperatorCallsign, StringComparison.Ordinal))
            )
        {
            _applyingLookup = true;
            WorkedOperatorCallsign = normalized;
            _applyingLookup = false;
            _lastAutoWorkedOperatorCallsign = normalized;
        }

        RestartLookupForWorkedCallsign(normalized);
    }

    partial void OnWorkedOperatorCallsignChanged(string value)
    {
        TrackManualLookupField(nameof(WorkedOperatorCallsign));
        if (_initialized && !_applyingLookup)
        {
            DisposeLookupCts();
            IsLookingUp = false;
            LookupStatusText = string.Empty;
        }
        if (string.IsNullOrWhiteSpace(value))
        {
            _lastAutoWorkedOperatorCallsign = string.Empty;
        }
    }

    partial void OnWorkedOperatorNameChanged(string value) => TrackManualLookupField(nameof(WorkedOperatorName));
    partial void OnWorkedGridChanged(string value) => TrackManualLookupField(nameof(WorkedGrid));
    partial void OnWorkedCountryChanged(string value) => TrackManualLookupField(nameof(WorkedCountry));
    partial void OnWorkedStateChanged(string value) => TrackManualLookupField(nameof(WorkedState));
    partial void OnWorkedCountyChanged(string value) => TrackManualLookupField(nameof(WorkedCounty));
    partial void OnWorkedContinentChanged(string value) => TrackManualLookupField(nameof(WorkedContinent));
    partial void OnWorkedIotaChanged(string value) => TrackManualLookupField(nameof(WorkedIota));
    partial void OnWorkedDxccChanged(string value) => TrackManualLookupField(nameof(WorkedDxcc));
    partial void OnWorkedCqZoneChanged(string value) => TrackManualLookupField(nameof(WorkedCqZone));
    partial void OnWorkedItuZoneChanged(string value) => TrackManualLookupField(nameof(WorkedItuZone));

    private void TrackManualLookupField(string field)
    {
        if (_initialized && !_applyingLookup)
        {
            _lookupOwnedFields.Remove(field);
            _lookupManualFields.Add(field);
        }
    }

    partial void OnCwDecodeRxWpmTextChanged(string value)
    {
        OnPropertyChanged(nameof(CwTranscriptSummary));
        OnPropertyChanged(nameof(CwTranscriptSourceBadge));
    }

    partial void OnCwDecodeTranscriptChanged(string value)
    {
        OnPropertyChanged(nameof(CwTranscriptSummary));
        OnPropertyChanged(nameof(CwTranscriptPreview));
        OnPropertyChanged(nameof(HasCwTranscriptContent));
    }

    /// <summary>
    /// True when CW WPM or transcript is populated. Used to show a "no data" state in the
    /// Transcript tab without hiding the editable fields.
    /// </summary>
    public bool HasCwTranscriptContent =>
        !string.IsNullOrWhiteSpace(CwDecodeTranscript) || !string.IsNullOrWhiteSpace(CwDecodeRxWpmText);

    /// <summary>
    /// Compact summary line shown on the Core tab so the operator can see at-a-glance whether
    /// CW decoder data is captured without leaving the section.
    /// </summary>
    public string CwTranscriptSummary
    {
        get
        {
            var hasWpm = !string.IsNullOrWhiteSpace(CwDecodeRxWpmText);
            var hasText = !string.IsNullOrWhiteSpace(CwDecodeTranscript);
            if (!hasWpm && !hasText)
            {
                return "No CW decoder data captured.";
            }

            var parts = new List<string>(2);
            if (hasWpm)
            {
                parts.Add(string.Concat(CwDecodeRxWpmText.Trim(), " WPM"));
            }

            if (hasText)
            {
                parts.Add(string.Concat(
                    CwDecodeTranscript.Length.ToString(CultureInfo.InvariantCulture),
                    " chars"));
            }

            return string.Join(" \u00B7 ", parts);
        }
    }

    /// <summary>
    /// First ~80 characters of the CW transcript with newlines collapsed, for the Core tab preview.
    /// </summary>
    public string CwTranscriptPreview
    {
        get
        {
            if (string.IsNullOrWhiteSpace(CwDecodeTranscript))
            {
                return string.Empty;
            }

            var collapsed = CwDecodeTranscript.Replace('\n', ' ').Replace('\r', ' ').Trim();
            return collapsed.Length <= 80 ? collapsed : string.Concat(collapsed.AsSpan(0, 79), "\u2026");
        }
    }

    /// <summary>
    /// Source-and-metric badge shown atop each transcript section in the Transcript tab.
    /// Designed to be reused for future voice STT sections (e.g. "Voice STT \u00B7 Whisper").
    /// </summary>
    public string CwTranscriptSourceBadge =>
        string.IsNullOrWhiteSpace(CwDecodeRxWpmText)
            ? "CW decoder (RX)"
            : string.Concat("CW decoder (RX) \u00B7 ", CwDecodeRxWpmText.Trim(), " WPM");

    [RelayCommand]
    private void ShowTranscriptTab()
    {
        SelectedTabIndex = 5;
    }

    [RelayCommand]
    private void Close()
    {
        DisposeLookupCts();
        CloseRequested?.Invoke(this, EventArgs.Empty);
    }

    [RelayCommand]
    private async Task SaveAsync()
    {
        if (IsSaving)
        {
            return;
        }

        if (!TryBuildQso(out var qso, out var error))
        {
            StatusText = error ?? "Unable to build QSO.";
            return;
        }

        IsSaving = true;
        StatusText = IsEditingExisting ? "Saving changes..." : "Logging QSO...";

        try
        {
            if (IsEditingExisting)
            {
                var response = await _engine.UpdateQsoAsync(qso);
                if (!response.Success)
                {
                    StatusText = string.IsNullOrWhiteSpace(response.Error)
                        ? $"Update failed for {qso.WorkedCallsign}."
                        : $"Update failed: {response.Error}";
                    return;
                }

                StatusText = $"Updated {qso.WorkedCallsign}.";
            }
            else
            {
                // Auto-fill CW WPM/transcript from the live decoder if the
                // operator hasn't typed values manually. Mirrors the
                // simple-logger path so QSOs logged via the full card
                // get the same CW enrichment.
                var cwStart = qso.UtcTimestamp?.ToDateTimeOffset() ?? DateTimeOffset.UtcNow;
                var cwEnd = qso.UtcEndTimestamp?.ToDateTimeOffset() ?? DateTimeOffset.UtcNow;
                _logger?.EnrichFromCwDecoder(qso, cwStart, cwEnd);

                var response = await _engine.LogQsoAsync(qso);
                LocalId = response.LocalId;
                StatusText = $"Logged {qso.WorkedCallsign}.";

                if (_logger is not null)
                {
                    _logger.ClearCommand.Execute(null);
                    _logger.LogStatusText = StatusText;
                }
            }

            Saved?.Invoke(this, EventArgs.Empty);
            CloseRequested?.Invoke(this, EventArgs.Empty);
        }
        catch (RpcException ex)
        {
            StatusText = $"Error: {ex.Status.Detail}";
        }
        finally
        {
            IsSaving = false;
        }
    }

    [RelayCommand]
    private async Task LookupWorkedCallsignAsync()
    {
        var lookupCallsign = NormalizeToken(
            FirstNonBlank(WorkedOperatorCallsign, WorkedCallsign),
            uppercase: true);
        if (lookupCallsign.Length == 0)
        {
            LookupStatusText = "Enter a callsign to look up.";
            return;
        }

        DisposeLookupCts();
        _lookupCts = new CancellationTokenSource();
        var ct = _lookupCts.Token;
        var generation = _lookupGeneration;
        PrepareForLookup(lookupCallsign);
        IsLookingUp = true;
        LookupStatusText = $"Looking up {lookupCallsign}...";

        try
        {
            var status = await ExecuteLookupAsync(lookupCallsign, updateStatusText: true, generation, ct);
            if (IsCurrentLookup(generation, ct))
            {
                LookupStatusText = status;
            }
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested)
        {
        }
        catch (RpcException ex)
        {
            if (IsCurrentLookup(generation, ct))
            {
                LookupStatusText = $"Lookup error: {ex.Status.Detail}";
            }
        }
        catch (InvalidOperationException ex)
        {
            if (IsCurrentLookup(generation, ct))
            {
                LookupStatusText = $"Lookup error: {ex.Message}";
            }
        }
        finally
        {
            if (generation == _lookupGeneration)
            {
                IsLookingUp = false;
            }
        }
    }

    private void SeedFromLogger(QsoLoggerViewModel logger)
    {
        WorkedCallsign = logger.Callsign.Trim().ToUpperInvariant();
        WorkedOperatorCallsign = WorkedCallsign;
        _lastAutoWorkedOperatorCallsign = WorkedOperatorCallsign;
        SelectedBand = ProtoEnumDisplay.ForBand(logger.SelectedBand.ProtoBand);
        SelectedMode = ProtoEnumDisplay.ForMode(logger.SelectedMode.ProtoMode);
        Submode = logger.SelectedMode.Submode ?? string.Empty;
        FrequencyMhz = logger.FrequencyMhz;
        RstSent = logger.RstSent;
        RstReceived = logger.RstRcvd;
        ContestId = logger.ContestId;
        ExchangeSent = logger.ExchangeSent;
        Comment = logger.Comment;
        Notes = logger.Notes;
        UtcStartText = FormatTimestamp(logger.SuggestedUtcStart);
        UtcEndText = FormatTimestamp(DateTimeOffset.UtcNow);
        SyncStatusText = BuildSyncStatus(SyncStatus.LocalOnly);

        if (logger.LastLookupRecord is { } record)
        {
            ApplyLookup(record, logger.Callsign);
        }
    }

    private void SeedFromStationProfile(StationProfile? profile)
    {
        if (profile is null)
        {
            return;
        }

        StationCallsign = FirstNonBlank(StationCallsign, profile.StationCallsign) ?? string.Empty;
        SnapshotProfileName = FirstNonBlank(SnapshotProfileName, profile.ProfileName) ?? string.Empty;
        SnapshotStationCallsign = FirstNonBlank(SnapshotStationCallsign, profile.StationCallsign) ?? string.Empty;
        SnapshotOperatorCallsign = FirstNonBlank(SnapshotOperatorCallsign, profile.OperatorCallsign) ?? string.Empty;
        SnapshotOperatorName = FirstNonBlank(SnapshotOperatorName, profile.OperatorName) ?? string.Empty;
        SnapshotGrid = FirstNonBlank(SnapshotGrid, profile.Grid) ?? string.Empty;
        SnapshotCounty = FirstNonBlank(SnapshotCounty, profile.County) ?? string.Empty;
        SnapshotState = FirstNonBlank(SnapshotState, profile.State) ?? string.Empty;
        SnapshotCountry = FirstNonBlank(SnapshotCountry, profile.Country) ?? string.Empty;
        SnapshotArrlSection = FirstNonBlank(SnapshotArrlSection, profile.ArrlSection) ?? string.Empty;

        if (string.IsNullOrWhiteSpace(SnapshotDxcc) && profile.HasDxcc)
        {
            SnapshotDxcc = profile.Dxcc.ToString(CultureInfo.InvariantCulture);
        }

        if (string.IsNullOrWhiteSpace(SnapshotCqZone) && profile.HasCqZone)
        {
            SnapshotCqZone = profile.CqZone.ToString(CultureInfo.InvariantCulture);
        }

        if (string.IsNullOrWhiteSpace(SnapshotItuZone) && profile.HasItuZone)
        {
            SnapshotItuZone = profile.ItuZone.ToString(CultureInfo.InvariantCulture);
        }

        if (string.IsNullOrWhiteSpace(SnapshotLatitude) && profile.HasLatitude)
        {
            SnapshotLatitude = profile.Latitude.ToString("0.####", CultureInfo.InvariantCulture);
        }

        if (string.IsNullOrWhiteSpace(SnapshotLongitude) && profile.HasLongitude)
        {
            SnapshotLongitude = profile.Longitude.ToString("0.####", CultureInfo.InvariantCulture);
        }
    }

    private void SeedFromQso(QsoRecord qso)
    {
        WorkedCallsign = qso.WorkedCallsign;
        StationCallsign = qso.StationCallsign;
        UtcStartText = FormatTimestamp(qso.UtcTimestamp);
        UtcEndText = FormatTimestamp(qso.UtcEndTimestamp);
        SelectedBand = ProtoEnumDisplay.ForBand(qso.Band);
        SelectedMode = ProtoEnumDisplay.ForMode(qso.Mode);
        Submode = qso.Submode ?? string.Empty;
        FrequencyMhz = qso.HasFrequencyHz ? FormatFrequencyMhz(qso.FrequencyHz)
#pragma warning disable CS0612
            : qso.HasFrequencyKhz ? FormatFrequencyMhz(qso.FrequencyKhz * 1000)
#pragma warning restore CS0612
            : string.Empty;
        RstSent = FormatRst(qso.RstSent);
        RstReceived = FormatRst(qso.RstReceived);
        TxPower = qso.TxPower ?? string.Empty;
        WorkedOperatorCallsign = FirstNonBlank(qso.WorkedOperatorCallsign, qso.WorkedCallsign) ?? string.Empty;
        _lastAutoWorkedOperatorCallsign = WorkedOperatorCallsign;
        if (qso.HasWorkedOperatorCallsign
            && !string.Equals(qso.WorkedOperatorCallsign, qso.WorkedCallsign, StringComparison.OrdinalIgnoreCase))
        {
            _lookupManualFields.Add(nameof(WorkedOperatorCallsign));
        }
        WorkedOperatorName = qso.WorkedOperatorName ?? string.Empty;
        WorkedGrid = qso.WorkedGrid ?? string.Empty;
        WorkedCountry = qso.WorkedCountry ?? string.Empty;
        WorkedDxcc = qso.HasWorkedDxcc ? qso.WorkedDxcc.ToString(CultureInfo.InvariantCulture) : string.Empty;
        WorkedState = qso.WorkedState ?? string.Empty;
        WorkedCqZone = qso.HasWorkedCqZone ? qso.WorkedCqZone.ToString(CultureInfo.InvariantCulture) : string.Empty;
        WorkedItuZone = qso.HasWorkedItuZone ? qso.WorkedItuZone.ToString(CultureInfo.InvariantCulture) : string.Empty;
        WorkedCounty = qso.WorkedCounty ?? string.Empty;
        WorkedIota = qso.WorkedIota ?? string.Empty;
        WorkedContinent = qso.WorkedContinent ?? string.Empty;
        WorkedArrlSection = qso.WorkedArrlSection ?? string.Empty;
        Skcc = qso.Skcc ?? string.Empty;
        SelectedQslSentStatus = FormatQslStatus(qso.QslSentStatus);
        SelectedQslReceivedStatus = FormatQslStatus(qso.QslReceivedStatus);
        LotwSent = qso.HasLotwSent ? qso.LotwSent : null;
        LotwReceived = qso.HasLotwReceived ? qso.LotwReceived : null;
        EqslSent = qso.HasEqslSent ? qso.EqslSent : null;
        EqslReceived = qso.HasEqslReceived ? qso.EqslReceived : null;
        QslSentDateText = FormatDate(qso.QslSentDate);
        QslReceivedDateText = FormatDate(qso.QslReceivedDate);
        QrzLogId = qso.QrzLogid ?? string.Empty;
        QrzBookId = qso.QrzBookid ?? string.Empty;
        ContestId = qso.ContestId ?? string.Empty;
        SerialSent = qso.SerialSent ?? string.Empty;
        SerialReceived = qso.SerialReceived ?? string.Empty;
        ExchangeSent = qso.ExchangeSent ?? string.Empty;
        ExchangeReceived = qso.ExchangeReceived ?? string.Empty;
        PropMode = qso.PropMode ?? string.Empty;
        SatName = qso.SatName ?? string.Empty;
        SatMode = qso.SatMode ?? string.Empty;
        Notes = qso.Notes ?? string.Empty;
        Comment = qso.Comment ?? string.Empty;
        CwDecodeRxWpmText = qso.HasCwDecodeRxWpm
            ? qso.CwDecodeRxWpm.ToString(CultureInfo.InvariantCulture)
            : string.Empty;
        CwDecodeTranscript = qso.HasCwDecodeTranscript ? (qso.CwDecodeTranscript ?? string.Empty) : string.Empty;
        LocalId = qso.LocalId;
        SyncStatusText = BuildSyncStatus(qso.SyncStatus);
        CreatedAtText = FormatTimestamp(qso.CreatedAt);
        UpdatedAtText = FormatTimestamp(qso.UpdatedAt);
        ExtraFieldsText = FormatExtraFields(qso.ExtraFields);

        if (qso.StationSnapshot is { } snapshot)
        {
            SnapshotProfileName = snapshot.ProfileName ?? string.Empty;
            SnapshotStationCallsign = snapshot.StationCallsign;
            SnapshotOperatorCallsign = snapshot.OperatorCallsign ?? string.Empty;
            SnapshotOperatorName = snapshot.OperatorName ?? string.Empty;
            SnapshotGrid = snapshot.Grid ?? string.Empty;
            SnapshotCounty = snapshot.County ?? string.Empty;
            SnapshotState = snapshot.State ?? string.Empty;
            SnapshotCountry = snapshot.Country ?? string.Empty;
            SnapshotDxcc = snapshot.HasDxcc ? snapshot.Dxcc.ToString(CultureInfo.InvariantCulture) : string.Empty;
            SnapshotCqZone = snapshot.HasCqZone ? snapshot.CqZone.ToString(CultureInfo.InvariantCulture) : string.Empty;
            SnapshotItuZone = snapshot.HasItuZone ? snapshot.ItuZone.ToString(CultureInfo.InvariantCulture) : string.Empty;
            SnapshotLatitude = snapshot.HasLatitude ? snapshot.Latitude.ToString("0.####", CultureInfo.InvariantCulture) : string.Empty;
            SnapshotLongitude = snapshot.HasLongitude ? snapshot.Longitude.ToString("0.####", CultureInfo.InvariantCulture) : string.Empty;
            SnapshotArrlSection = snapshot.ArrlSection ?? string.Empty;
        }
    }

    private void ApplyLookup(CallsignRecord record, string lookupCallsign, bool refreshExisting = false)
    {
        var replace = refreshExisting || (_sourceQso is not null
            && !string.Equals(lookupCallsign, _sourceQso.WorkedCallsign, StringComparison.OrdinalIgnoreCase));
        _lastLookupRecord = record;
        _lookupCallsign = lookupCallsign;
        ApplyLookupField(nameof(WorkedOperatorCallsign), WorkedOperatorCallsign, FirstNonBlank(record.Callsign, record.CrossRef, WorkedCallsign), value => WorkedOperatorCallsign = value);
        if (!_lookupManualFields.Contains(nameof(WorkedOperatorCallsign)))
        {
            _lastAutoWorkedOperatorCallsign = WorkedOperatorCallsign;
        }
        ApplyLookupField(nameof(WorkedOperatorName), WorkedOperatorName, BuildName(record), value => WorkedOperatorName = value, replace);
        if (!WorkedCallsign.Contains('/', StringComparison.Ordinal))
        {
            ApplyLookupField(nameof(WorkedGrid), WorkedGrid, record.GridSquare, value => WorkedGrid = value, replace);
        }
        else if (replace)
        {
            ApplyLookupField(nameof(WorkedGrid), WorkedGrid, null, value => WorkedGrid = value, true);
        }
        ApplyLookupField(nameof(WorkedCountry), WorkedCountry, FirstNonBlank(record.DxccCountryName, record.Country), value => WorkedCountry = value, replace);
        ApplyLookupField(nameof(WorkedState), WorkedState, record.State, value => WorkedState = value, replace);
        ApplyLookupField(nameof(WorkedCounty), WorkedCounty, record.County, value => WorkedCounty = value, replace);
        ApplyLookupField(nameof(WorkedContinent), WorkedContinent, record.DxccContinent, value => WorkedContinent = value, replace);
        ApplyLookupField(nameof(WorkedIota), WorkedIota, record.Iota, value => WorkedIota = value, replace);
        ApplyLookupField(nameof(WorkedDxcc), WorkedDxcc, record.DxccEntityId == 0 ? null : record.DxccEntityId.ToString(CultureInfo.InvariantCulture), value => WorkedDxcc = value, replace);
        ApplyLookupField(nameof(WorkedCqZone), WorkedCqZone, record.HasCqZone ? record.CqZone.ToString(CultureInfo.InvariantCulture) : null, value => WorkedCqZone = value, replace);
        ApplyLookupField(nameof(WorkedItuZone), WorkedItuZone, record.HasItuZone ? record.ItuZone.ToString(CultureInfo.InvariantCulture) : null, value => WorkedItuZone = value, replace);
    }

    private void ApplyLookupField(string field, string current, string? candidate, Action<string> set, bool replace = false)
    {
        if (_lookupManualFields.Contains(field) || (!replace && (!string.IsNullOrWhiteSpace(current) || string.IsNullOrWhiteSpace(candidate))))
        {
            return;
        }
        if (string.Equals(current, candidate ?? string.Empty, StringComparison.Ordinal))
        {
            return;
        }
        _applyingLookup = true;
        try
        { set(candidate ?? string.Empty); }
        finally { _applyingLookup = false; }
        _lookupOwnedFields.Add(field);
    }

    private static string BuildLookupStatusText(string lookupCallsign, LookupResult result)
    {
        var cacheSuffix = result.CacheHit ? " (cached)" : string.Empty;
        return result.LookupLatencyMs > 0
            ? $"Loaded {lookupCallsign} in {result.LookupLatencyMs} ms{cacheSuffix}."
            : $"Loaded {lookupCallsign}{cacheSuffix}.";
    }

    private void RestartLookupForWorkedCallsign(string workedCallsign)
    {
        DisposeLookupCts();
        IsLookingUp = false;
        LookupStatusText = string.Empty;

        if (workedCallsign.Length < 3)
        {
            ClearAppliedLookupFields();
            LookupStatusText = string.Empty;
            return;
        }

        _lookupCts = new CancellationTokenSource();
        _ = DebouncedLookupAsync(workedCallsign, _lookupGeneration, _lookupCts.Token);
    }

    private async Task DebouncedLookupAsync(string callsign, long generation, CancellationToken ct)
    {
        try
        {
            await Task.Delay(LookupDebounceDelay, ct);
        }
        catch (TaskCanceledException)
        {
            return;
        }

        if (!IsCurrentLookup(generation, ct))
        {
            return;
        }

        PrepareForLookup(callsign);
        LookupStatusText = "Looking up...";

        try
        {
            var status = await ExecuteLookupAsync(callsign, updateStatusText: false, generation, ct);
            if (IsCurrentLookup(generation, ct))
            {
                LookupStatusText = status;
            }
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested)
        {
        }
        catch (RpcException)
        {
            if (IsCurrentLookup(generation, ct))
            {
                LookupStatusText = "Lookup error";
            }
        }
        catch (InvalidOperationException)
        {
            if (IsCurrentLookup(generation, ct))
            {
                LookupStatusText = "Lookup error";
            }
        }
    }

    private bool IsCurrentLookup(long generation, CancellationToken ct) =>
        !ct.IsCancellationRequested && generation == _lookupGeneration;

    private async Task<string> ExecuteLookupAsync(string lookupCallsign, bool updateStatusText, long generation, CancellationToken ct)
    {
        var response = await _engine.LookupCallsignAsync(lookupCallsign, ct);
        if (!IsCurrentLookup(generation, ct))
        {
            return LookupStatusText;
        }

        var result = response.Result;
        if (result.State == LookupState.Found && result.Record is { } record)
        {
            ApplyLookup(record, lookupCallsign, refreshExisting: updateStatusText);
            return updateStatusText ? BuildLookupStatusText(lookupCallsign, result) : string.Empty;
        }

        ClearAppliedLookupFields();
        if (result.State == LookupState.NotFound)
        {
            return updateStatusText ? $"Callsign '{lookupCallsign}' not found." : "Not found";
        }

        return result.ErrorMessage ?? $"Lookup failed ({result.State}).";
    }

    private void PrepareForLookup(string lookupCallsign)
    {
        if (_lastLookupRecord is null)
        {
            return;
        }

        if (string.Equals(_lookupCallsign, lookupCallsign, StringComparison.OrdinalIgnoreCase))
        {
            return;
        }

        ClearAppliedLookupFields();
    }

    private void ClearAppliedLookupFields()
    {
        if (_lastLookupRecord is null)
        {
            return;
        }

        ClearAutoField(nameof(WorkedOperatorName), value => WorkedOperatorName = value);
        ClearAutoField(nameof(WorkedGrid), value => WorkedGrid = value);
        ClearAutoField(nameof(WorkedCountry), value => WorkedCountry = value);
        ClearAutoField(nameof(WorkedState), value => WorkedState = value);
        ClearAutoField(nameof(WorkedCounty), value => WorkedCounty = value);
        ClearAutoField(nameof(WorkedContinent), value => WorkedContinent = value);
        ClearAutoField(nameof(WorkedIota), value => WorkedIota = value);
        ClearAutoField(nameof(WorkedDxcc), value => WorkedDxcc = value);
        ClearAutoField(nameof(WorkedCqZone), value => WorkedCqZone = value);
        ClearAutoField(nameof(WorkedItuZone), value => WorkedItuZone = value);

        _lastLookupRecord = null;
        _lookupCallsign = string.Empty;
    }

    private void ClearAutoField(string field, Action<string> clear)
    {
        if (_lookupOwnedFields.Remove(field))
        {
            _applyingLookup = true;
            try
            { clear(string.Empty); }
            finally { _applyingLookup = false; }
        }
    }

    public void Dispose()
    {
        DisposeLookupCts();
        GC.SuppressFinalize(this);
    }

    private void DisposeLookupCts()
    {
        _lookupGeneration++;
        if (_lookupCts is null)
        {
            return;
        }

        _lookupCts.Cancel();
        _lookupCts.Dispose();
        _lookupCts = null;
    }

    private void InitializeStationTabState()
    {
        ShowAdvancedStationFields = HasAdvancedStationSnapshotValues();
    }

    private bool HasAdvancedStationSnapshotValues() =>
        !string.IsNullOrWhiteSpace(SnapshotProfileName)
        || !string.IsNullOrWhiteSpace(SnapshotArrlSection)
        || !string.IsNullOrWhiteSpace(SnapshotDxcc)
        || !string.IsNullOrWhiteSpace(SnapshotCqZone)
        || !string.IsNullOrWhiteSpace(SnapshotItuZone)
        || !string.IsNullOrWhiteSpace(SnapshotLatitude)
        || !string.IsNullOrWhiteSpace(SnapshotLongitude);

    private bool TryBuildQso(out QsoRecord qso, out string? error)
    {
        error = null;
        var working = _sourceQso?.Clone() ?? new QsoRecord();

        if (!TryParseTimestamp(UtcStartText, required: true, out var utcStart))
        {
            qso = new QsoRecord();
            error = "Invalid UTC start. Use yyyy-MM-dd HH:mm or an ISO-8601 timestamp.";
            return false;
        }

        var workedCallsign = NormalizeToken(WorkedCallsign, uppercase: true);
        if (workedCallsign.Length == 0)
        {
            qso = new QsoRecord();
            error = "Callsign is required.";
            return false;
        }

        var band = _sourceQso?.Band ?? Band.Unspecified;
        if ((_sourceQso is null || !StringComparer.Ordinal.Equals(SelectedBand, ProtoEnumDisplay.ForBand(_sourceQso.Band)))
            && !ProtoEnumDisplay.TryParseBand(SelectedBand, out band))
        {
            qso = new QsoRecord();
            error = $"Invalid band: {SelectedBand}.";
            return false;
        }

        var mode = _sourceQso?.Mode ?? Mode.Unspecified;
        if ((_sourceQso is null || !StringComparer.Ordinal.Equals(SelectedMode, ProtoEnumDisplay.ForMode(_sourceQso.Mode)))
            && !ProtoEnumDisplay.TryParseMode(SelectedMode, out mode))
        {
            qso = new QsoRecord();
            error = $"Invalid mode: {SelectedMode}.";
            return false;
        }

        working.WorkedCallsign = workedCallsign;
        working.StationCallsign = NormalizeToken(StationCallsign, uppercase: true);
        if (_sourceQso is null || !StringComparer.Ordinal.Equals(UtcStartText, FormatTimestamp(_sourceQso.UtcTimestamp)))
        {
            working.UtcTimestamp = Timestamp.FromDateTimeOffset(utcStart);
        }
        working.Band = band;
        working.Mode = mode;

        if ((_sourceQso is null || !StringComparer.Ordinal.Equals(UtcEndText, FormatTimestamp(_sourceQso.UtcEndTimestamp)))
            && !TryApplyOptionalTimestamp(
                UtcEndText,
                required: false,
                value => working.UtcEndTimestamp = Timestamp.FromDateTimeOffset(value),
                () => working.UtcEndTimestamp = null,
                "UTC end",
                out error)
            || ((_sourceQso is null || !StringComparer.Ordinal.Equals(FrequencyMhz, FormatSourceFrequency(_sourceQso))) && !TryApplyFrequency(
                FrequencyMhz,
                hz =>
                {
                    working.FrequencyHz = hz;
#pragma warning disable CS0612
                    working.FrequencyKhz = (hz + 500) / 1000;
#pragma warning restore CS0612
                },
                () =>
                {
                    working.ClearFrequencyHz();
#pragma warning disable CS0612
                    working.ClearFrequencyKhz();
#pragma warning restore CS0612
                },
                out error))
            || ((_sourceQso is null || !StringComparer.Ordinal.Equals(RstSent, FormatRst(_sourceQso.RstSent))) && !TryApplyOptionalRst(
                RstSent,
                value => working.RstSent = value,
                () => working.RstSent = null,
                "RST sent",
                out error))
            || ((_sourceQso is null || !StringComparer.Ordinal.Equals(RstReceived, FormatRst(_sourceQso.RstReceived))) && !TryApplyOptionalRst(
                RstReceived,
                value => working.RstReceived = value,
                () => working.RstReceived = null,
                "RST received",
                out error))
            || ((_sourceQso is null || !StringComparer.Ordinal.Equals(QslSentDateText, FormatDate(_sourceQso.QslSentDate))) && !TryApplyOptionalTimestamp(
                QslSentDateText,
                required: false,
                value => working.QslSentDate = Timestamp.FromDateTimeOffset(value),
                () => working.QslSentDate = null,
                "QSL sent date",
                out error))
            || ((_sourceQso is null || !StringComparer.Ordinal.Equals(QslReceivedDateText, FormatDate(_sourceQso.QslReceivedDate))) && !TryApplyOptionalTimestamp(
                QslReceivedDateText,
                required: false,
                value => working.QslReceivedDate = Timestamp.FromDateTimeOffset(value),
                () => working.QslReceivedDate = null,
                "QSL received date",
                out error))
            || !TryApplyOptionalUInt(WorkedDxcc, "DXCC", value => working.WorkedDxcc = value, working.ClearWorkedDxcc, out error)
            || !TryApplyOptionalUInt(WorkedCqZone, "CQ zone", value => working.WorkedCqZone = value, working.ClearWorkedCqZone, out error)
            || !TryApplyOptionalUInt(WorkedItuZone, "ITU zone", value => working.WorkedItuZone = value, working.ClearWorkedItuZone, out error))
        {
            qso = new QsoRecord();
            return false;
        }

        if (_sourceQso is not null && mode != _sourceQso.Mode && StringComparer.Ordinal.Equals(Submode, _sourceQso.Submode ?? string.Empty))
        {
            working.ClearSubmode();
        }
        else
        {
            ApplyEditedOptionalString(Submode, _sourceQso?.Submode, value => working.Submode = value, working.ClearSubmode, uppercase: true);
        }
        ApplyEditedOptionalString(TxPower, _sourceQso?.TxPower, value => working.TxPower = value, working.ClearTxPower);
        if (_sourceQso is null || _sourceQso.HasWorkedOperatorCallsign || _lookupManualFields.Contains(nameof(WorkedOperatorCallsign)))
        {
            ApplyEditedOptionalString(WorkedOperatorCallsign, _sourceQso is null ? null : FirstNonBlank(_sourceQso.WorkedOperatorCallsign, _sourceQso.WorkedCallsign), value => working.WorkedOperatorCallsign = value, working.ClearWorkedOperatorCallsign, uppercase: true);
        }
        ApplyEditedOptionalString(WorkedOperatorName, _sourceQso?.WorkedOperatorName, value => working.WorkedOperatorName = value, working.ClearWorkedOperatorName);
        ApplyEditedOptionalString(WorkedGrid, _sourceQso?.WorkedGrid, value => working.WorkedGrid = value, working.ClearWorkedGrid, uppercase: true);
        ApplyEditedOptionalString(WorkedCountry, _sourceQso?.WorkedCountry, value => working.WorkedCountry = value, working.ClearWorkedCountry);
        ApplyEditedOptionalString(WorkedState, _sourceQso?.WorkedState, value => working.WorkedState = value, working.ClearWorkedState);
        ApplyEditedOptionalString(WorkedCounty, _sourceQso?.WorkedCounty, value => working.WorkedCounty = value, working.ClearWorkedCounty);
        ApplyEditedOptionalString(WorkedIota, _sourceQso?.WorkedIota, value => working.WorkedIota = value, working.ClearWorkedIota, uppercase: true);
        ApplyEditedOptionalString(WorkedContinent, _sourceQso?.WorkedContinent, value => working.WorkedContinent = value, working.ClearWorkedContinent, uppercase: true);
        ApplyEditedOptionalString(WorkedArrlSection, _sourceQso?.WorkedArrlSection, value => working.WorkedArrlSection = value, working.ClearWorkedArrlSection, uppercase: true);
        ApplyEditedOptionalString(Skcc, _sourceQso?.Skcc, value => working.Skcc = value, working.ClearSkcc, uppercase: true);
        ApplyEditedOptionalString(QrzLogId, _sourceQso?.QrzLogid, value => working.QrzLogid = value, working.ClearQrzLogid);
        ApplyEditedOptionalString(QrzBookId, _sourceQso?.QrzBookid, value => working.QrzBookid = value, working.ClearQrzBookid);
        ApplyEditedOptionalString(ContestId, _sourceQso?.ContestId, value => working.ContestId = value, working.ClearContestId);
        ApplyEditedOptionalString(SerialSent, _sourceQso?.SerialSent, value => working.SerialSent = value, working.ClearSerialSent);
        ApplyEditedOptionalString(SerialReceived, _sourceQso?.SerialReceived, value => working.SerialReceived = value, working.ClearSerialReceived);
        ApplyEditedOptionalString(ExchangeSent, _sourceQso?.ExchangeSent, value => working.ExchangeSent = value, working.ClearExchangeSent);
        ApplyEditedOptionalString(ExchangeReceived, _sourceQso?.ExchangeReceived, value => working.ExchangeReceived = value, working.ClearExchangeReceived);
        ApplyEditedOptionalString(PropMode, _sourceQso?.PropMode, value => working.PropMode = value, working.ClearPropMode, uppercase: true);
        ApplyEditedOptionalString(SatName, _sourceQso?.SatName, value => working.SatName = value, working.ClearSatName, uppercase: true);
        ApplyEditedOptionalString(SatMode, _sourceQso?.SatMode, value => working.SatMode = value, working.ClearSatMode, uppercase: true);
        ApplyEditedOptionalString(Notes, _sourceQso?.Notes, value => working.Notes = value, working.ClearNotes);
        ApplyEditedOptionalString(Comment, _sourceQso?.Comment, value => working.Comment = value, working.ClearComment);
        ApplyEditedOptionalString(CwDecodeTranscript, _sourceQso?.CwDecodeTranscript, value => working.CwDecodeTranscript = value, working.ClearCwDecodeTranscript);
        if (_sourceQso is not null && StringComparer.Ordinal.Equals(
            CwDecodeRxWpmText,
            _sourceQso.HasCwDecodeRxWpm ? _sourceQso.CwDecodeRxWpm.ToString(CultureInfo.InvariantCulture) : string.Empty))
        {
            // Keep the original value when the displayed value is unchanged.
        }
        else if (string.IsNullOrWhiteSpace(CwDecodeRxWpmText))
        {
            working.ClearCwDecodeRxWpm();
        }
        else if (uint.TryParse(CwDecodeRxWpmText, NumberStyles.None, CultureInfo.InvariantCulture, out var parsedRxWpm) && parsedRxWpm > 0)
        {
            working.CwDecodeRxWpm = parsedRxWpm;
        }
        else
        {
            qso = new QsoRecord();
            error = "Invalid CW decode speed. Use a positive whole number.";
            return false;
        }

        if (_sourceQso is null || !StringComparer.Ordinal.Equals(SelectedQslSentStatus, FormatQslStatus(_sourceQso.QslSentStatus)))
        {
            working.QslSentStatus = ParseQslStatus(SelectedQslSentStatus);
        }
        if (_sourceQso is null || !StringComparer.Ordinal.Equals(SelectedQslReceivedStatus, FormatQslStatus(_sourceQso.QslReceivedStatus)))
        {
            working.QslReceivedStatus = ParseQslStatus(SelectedQslReceivedStatus);
        }
        ApplyOptionalBool(LotwSent, value => working.LotwSent = value, working.ClearLotwSent);
        ApplyOptionalBool(LotwReceived, value => working.LotwReceived = value, working.ClearLotwReceived);
        ApplyOptionalBool(EqslSent, value => working.EqslSent = value, working.ClearEqslSent);
        ApplyOptionalBool(EqslReceived, value => working.EqslReceived = value, working.ClearEqslReceived);

        if (!TryApplyStationSnapshot(working, out error) || !TryApplyExtraFields(working, out error))
        {
            qso = new QsoRecord();
            return false;
        }

        qso = working;
        return true;
    }

    private bool TryApplyStationSnapshot(QsoRecord qso, out string? error)
    {
        error = null;
        if (_sourceQso is not null)
        {
            return true;
        }
        var hasAnySnapshotValue = !string.IsNullOrWhiteSpace(SnapshotProfileName)
            || !string.IsNullOrWhiteSpace(SnapshotStationCallsign)
            || !string.IsNullOrWhiteSpace(SnapshotOperatorCallsign)
            || !string.IsNullOrWhiteSpace(SnapshotOperatorName)
            || !string.IsNullOrWhiteSpace(SnapshotGrid)
            || !string.IsNullOrWhiteSpace(SnapshotCounty)
            || !string.IsNullOrWhiteSpace(SnapshotState)
            || !string.IsNullOrWhiteSpace(SnapshotCountry)
            || !string.IsNullOrWhiteSpace(SnapshotDxcc)
            || !string.IsNullOrWhiteSpace(SnapshotCqZone)
            || !string.IsNullOrWhiteSpace(SnapshotItuZone)
            || !string.IsNullOrWhiteSpace(SnapshotLatitude)
            || !string.IsNullOrWhiteSpace(SnapshotLongitude)
            || !string.IsNullOrWhiteSpace(SnapshotArrlSection);

        if (!hasAnySnapshotValue)
        {
            qso.StationSnapshot = null;
            return true;
        }

        var snapshot = qso.StationSnapshot?.Clone() ?? new StationSnapshot();
        snapshot.StationCallsign = NormalizeToken(SnapshotStationCallsign, uppercase: true);

        ApplyOptionalString(SnapshotProfileName, value => snapshot.ProfileName = value, snapshot.ClearProfileName);
        ApplyOptionalString(
            SnapshotOperatorCallsign,
            value => snapshot.OperatorCallsign = value,
            snapshot.ClearOperatorCallsign,
            uppercase: true);
        ApplyOptionalString(SnapshotOperatorName, value => snapshot.OperatorName = value, snapshot.ClearOperatorName);
        ApplyOptionalString(SnapshotGrid, value => snapshot.Grid = value, snapshot.ClearGrid, uppercase: true);
        ApplyOptionalString(SnapshotCounty, value => snapshot.County = value, snapshot.ClearCounty);
        ApplyOptionalString(SnapshotState, value => snapshot.State = value, snapshot.ClearState);
        ApplyOptionalString(SnapshotCountry, value => snapshot.Country = value, snapshot.ClearCountry);
        ApplyOptionalString(
            SnapshotArrlSection,
            value => snapshot.ArrlSection = value,
            snapshot.ClearArrlSection,
            uppercase: true);

        if (!TryApplyOptionalUInt(SnapshotDxcc, "snapshot DXCC", value => snapshot.Dxcc = value, snapshot.ClearDxcc, out error)
            || !TryApplyOptionalUInt(SnapshotCqZone, "snapshot CQ zone", value => snapshot.CqZone = value, snapshot.ClearCqZone, out error)
            || !TryApplyOptionalUInt(SnapshotItuZone, "snapshot ITU zone", value => snapshot.ItuZone = value, snapshot.ClearItuZone, out error)
            || !TryApplyOptionalDouble(
                SnapshotLatitude,
                "snapshot latitude",
                value => snapshot.Latitude = value,
                snapshot.ClearLatitude,
                out error)
            || !TryApplyOptionalDouble(
                SnapshotLongitude,
                "snapshot longitude",
                value => snapshot.Longitude = value,
                snapshot.ClearLongitude,
                out error))
        {
            return false;
        }

        qso.StationSnapshot = snapshot;
        return true;
    }

    private bool TryApplyExtraFields(QsoRecord qso, out string? error)
    {
        error = null;
        if (_sourceQso is not null
            && string.Equals(ExtraFieldsText, FormatExtraFields(_sourceQso.ExtraFields), StringComparison.Ordinal))
        {
            return true;
        }

        qso.ExtraFields.Clear();

        if (string.IsNullOrWhiteSpace(ExtraFieldsText))
        {
            return true;
        }

        var lines = ExtraFieldsText.Replace("\r", string.Empty, StringComparison.Ordinal).Split('\n');
        foreach (var rawLine in lines)
        {
            var line = rawLine.Trim();
            if (line.Length == 0)
            {
                continue;
            }

            var separatorIndex = line.IndexOf('=', StringComparison.Ordinal);
            if (separatorIndex <= 0)
            {
                error = $"Invalid extra field entry: {line}. Use KEY=value.";
                return false;
            }

            var key = NormalizeToken(line[..separatorIndex], uppercase: true);
            if (key.Length == 0)
            {
                error = $"Invalid extra field key: {line}.";
                return false;
            }

            qso.ExtraFields[key] = line[(separatorIndex + 1)..].Trim();
        }

        return true;
    }

    private static bool TryApplyFrequency(
        string value,
        Action<ulong> setter,
        Action clearer,
        out string? error)
    {
        error = null;
        var normalized = NoteOrNull(value);
        if (normalized is null)
        {
            clearer();
            return true;
        }

        if (FrequencyFormatter.TryParseMhzToHz(normalized, out var hz))
        {
            setter(hz);
            return true;
        }

        error = $"Invalid frequency: {value}. Use MHz such as 14.074.";
        return false;
    }

    private static string FormatFrequencyMhz(ulong hz)
    {
        return FrequencyFormatter.FormatMhz(hz);
    }

    private static string FormatSourceFrequency(QsoRecord qso)
    {
        if (qso.HasFrequencyHz)
        {
            return FormatFrequencyMhz(qso.FrequencyHz);
        }
#pragma warning disable CS0612
        return qso.HasFrequencyKhz ? FormatFrequencyMhz(qso.FrequencyKhz * 1000) : string.Empty;
#pragma warning restore CS0612
    }

    private static bool TryApplyOptionalRst(
        string value,
        Action<RstReport> setter,
        Action clearer,
        string fieldName,
        out string? error)
    {
        error = null;
        var normalized = NoteOrNull(value);
        if (normalized is null)
        {
            clearer();
            return true;
        }

        if (!SignalReportFormatter.TryParse(normalized, out var report))
        {
            error = $"Invalid {fieldName}: {value}. Use 59, 599, or a signed digital report such as -10.";
            return false;
        }

        setter(report);
        return true;
    }

    private static bool TryApplyOptionalTimestamp(
        string value,
        bool required,
        Action<DateTimeOffset> setter,
        Action clearer,
        string fieldName,
        out string? error)
    {
        error = null;
        if (TryParseTimestamp(value, required, out var parsed))
        {
            if (parsed == DateTimeOffset.MinValue)
            {
                clearer();
            }
            else
            {
                setter(parsed);
            }

            return true;
        }

        error = $"Invalid {fieldName}: {value}.";
        return false;
    }

    private static bool TryApplyOptionalUInt(
        string value,
        string fieldName,
        Action<uint> setter,
        Action clearer,
        out string? error)
    {
        error = null;
        var normalized = NoteOrNull(value);
        if (normalized is null)
        {
            clearer();
            return true;
        }

        if (uint.TryParse(normalized, NumberStyles.None, CultureInfo.InvariantCulture, out var parsed))
        {
            setter(parsed);
            return true;
        }

        error = $"Invalid {fieldName}: {value}.";
        return false;
    }

    private static bool TryApplyOptionalDouble(
        string value,
        string fieldName,
        Action<double> setter,
        Action clearer,
        out string? error)
    {
        error = null;
        var normalized = NoteOrNull(value);
        if (normalized is null)
        {
            clearer();
            return true;
        }

        if (double.TryParse(normalized, NumberStyles.Float, CultureInfo.InvariantCulture, out var parsed))
        {
            setter(parsed);
            return true;
        }

        error = $"Invalid {fieldName}: {value}.";
        return false;
    }

    private static void ApplyOptionalBool(bool? value, Action<bool> setter, Action clearer)
    {
        if (value.HasValue)
        {
            setter(value.Value);
        }
        else
        {
            clearer();
        }
    }

    private static bool TryParseTimestamp(string? value, bool required, out DateTimeOffset timestamp)
    {
        timestamp = DateTimeOffset.MinValue;
        var normalized = NoteOrNull(value);
        if (normalized is null)
        {
            return !required;
        }

        return DateTimeOffset.TryParseExact(
                   normalized,
                   TimestampFormats,
                   CultureInfo.InvariantCulture,
                   DateTimeStyles.AssumeUniversal | DateTimeStyles.AdjustToUniversal,
                   out timestamp)
               || DateTimeOffset.TryParse(
                   normalized,
                   CultureInfo.InvariantCulture,
                   DateTimeStyles.AssumeUniversal | DateTimeStyles.AdjustToUniversal,
                   out timestamp);
    }

    private static string FormatTimestamp(DateTimeOffset value) =>
        value.ToUniversalTime().ToString("yyyy-MM-dd HH:mm", CultureInfo.InvariantCulture);

    private static string FormatTimestamp(Timestamp? value) =>
        value is null ? string.Empty : FormatTimestamp(value.ToDateTimeOffset());

    private static string FormatDate(Timestamp? value) =>
        value is null
            ? string.Empty
            : value.ToDateTimeOffset().ToUniversalTime().ToString("yyyy-MM-dd", CultureInfo.InvariantCulture);

    private static string FormatRst(RstReport? report) => SignalReportFormatter.Format(report);

    private static string FormatQslStatus(QslStatus value) =>
        value switch
        {
            QslStatus.No => "No",
            QslStatus.Yes => "Yes",
            QslStatus.Requested => "Requested",
            QslStatus.Queued => "Queued",
            QslStatus.Ignore => "Ignore",
            _ => "-"
        };

    private static QslStatus ParseQslStatus(string? value) =>
        NormalizeToken(value, uppercase: true) switch
        {
            "NO" => QslStatus.No,
            "YES" => QslStatus.Yes,
            "REQUESTED" => QslStatus.Requested,
            "QUEUED" => QslStatus.Queued,
            "IGNORE" => QslStatus.Ignore,
            _ => QslStatus.Unspecified
        };

    private void ApplyEditedOptionalString(
        string value,
        string? original,
        Action<string> setter,
        Action clearer,
        bool uppercase = false)
    {
        if (_sourceQso is not null && StringComparer.Ordinal.Equals(value, original ?? string.Empty))
        {
            return;
        }

        ApplyOptionalString(value, setter, clearer, uppercase);
    }

    private static void ApplyOptionalString(
        string value,
        Action<string> setter,
        Action clearer,
        bool uppercase = false)
    {
        var normalized = NormalizeToken(value, uppercase);
        if (normalized.Length == 0)
        {
            clearer();
            return;
        }

        setter(normalized);
    }

    private static string NormalizeToken(string? value, bool uppercase = false)
    {
        if (string.IsNullOrWhiteSpace(value))
        {
            return string.Empty;
        }

        var normalized = value.Trim();
        return uppercase ? normalized.ToUpperInvariant() : normalized;
    }

    private static string? NoteOrNull(string? value) =>
        string.IsNullOrWhiteSpace(value) ? null : value.Trim();

    private static string BuildSyncStatus(SyncStatus value) =>
        value switch
        {
            SyncStatus.LocalOnly => "Local",
            SyncStatus.Synced => "Synced",
            SyncStatus.Modified => "Modified",
            SyncStatus.Conflict => "Conflict",
            _ => "Local"
        };

    private static string? FirstNonBlank(params string?[] values)
    {
        foreach (var value in values)
        {
            var normalized = NoteOrNull(value);
            if (normalized is not null)
            {
                return normalized;
            }
        }

        return null;
    }

    private static string BuildName(CallsignRecord record) =>
        FirstNonBlank(record.FormattedName, string.Join(" ", new[] { record.FirstName, record.LastName }.Where(static part => !string.IsNullOrWhiteSpace(part))))
        ?? string.Empty;

    private static string FormatExtraFields(MapField<string, string> extraFields)
    {
        if (extraFields.Count == 0)
        {
            return string.Empty;
        }

        return string.Join(
            Environment.NewLine,
            extraFields
                .OrderBy(static pair => pair.Key, StringComparer.Ordinal)
                .Select(static pair => $"{pair.Key}={pair.Value}"));
    }
}
