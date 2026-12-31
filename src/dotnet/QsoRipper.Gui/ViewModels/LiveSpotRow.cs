using System.Diagnostics;
using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using QsoRipper.Domain;
using QsoRipper.Gui.Utilities;
using QsoRipper.Shared.Formatting;
using QsoRipper.Shared.Portable;

namespace QsoRipper.Gui.ViewModels;

internal sealed class LiveSpotRow(Spot spot) : ObservableObject
{
    private readonly long _received = Stopwatch.GetTimestamp();
    private bool _markedStale = spot.Stale || spot.AgeSeconds >= 900;
    public Spot Report => spot;
    public string Program => ProtoEnumDisplay.ForSpotSource(spot.Source);
    public string Time => spot.SpottedAt?.ToDateTime().ToString("HH:mm", CultureInfo.InvariantCulture) ?? "?";
    public string Frequency => FrequencyFormatter.FormatMhz(spot.FrequencyHz);
    public string Mode => spot.Mode.Length == 0 ? "Unknown" : spot.ModeInferred ? spot.Mode + "?" : spot.Mode;
    public string Sites => string.Join(", ", spot.References);
    public string Direction => !spot.HasDistanceKm ? "" : spot.HasBearingDeg
        ? FormattableString.Invariant($"{spot.DistanceKm:0} km   {spot.BearingDeg:000}°")
        : FormattableString.Invariant($"{spot.DistanceKm:0} km");
    internal bool Stale => Expired(spot);
    public string State => _markedStale ? "Stale" : "";
    internal bool Expired(Spot report) => report.Stale || report.AgeSeconds + Stopwatch.GetElapsedTime(_received).TotalSeconds >= 900;

    internal void UpdateAge()
    {
        if (!_markedStale && Stale)
        {
            _markedStale = true;
            OnPropertyChanged(nameof(State));
        }
    }
    internal int BandIndex => Array.FindIndex(OperatorOptions.Bands, option => option.ProtoBand == spot.Band);
    internal int ModeIndex => Array.FindIndex(OperatorOptions.Modes, option => option.Label == (spot.Mode switch
    {
        "USB" or "LSB" => "SSB",
        "CWR" => "CW",
        _ => spot.Mode,
    }));

    internal string ModeHint => ModeIndex < 0
        ? (spot.Mode.Length == 0 ? "No mode reported." : $"Check {spot.Mode}.") + " Current mode retained."
        : spot.ModeInferred ? $"Check inferred {spot.Mode}." : "";

    internal bool SameReport(LiveSpotRow other) => spot.Source == other.Report.Source &&
        spot.Callsign == other.Report.Callsign && spot.FrequencyHz == other.Report.FrequencyHz &&
        spot.Mode == other.Report.Mode && spot.ModeInferred == other.Report.ModeInferred &&
        Equals(spot.SpottedAt, other.Report.SpottedAt) && spot.References.Equals(other.Report.References);

    internal string? WorkedSites(Spot? companion)
    {
        var text = string.Join(',', companion is null ? spot.References : spot.References.Concat(companion.References));
        return text.Length > 0 && PortableEntry.TryParse(text, out var parks, out var peak, out _)
            ? string.Join(',', peak is null ? parks : parks.Append(peak)) : null;
    }
}

internal sealed partial class QsoLoggerViewModel
{
    internal bool PrepareSpot(LiveSpotRow row, string sites, string status)
    {
        if (row.BandIndex < 0 || !string.IsNullOrWhiteSpace(Callsign) || !string.IsNullOrWhiteSpace(WorkedSites) ||
            RejectedCurrentDraft is not null || GetCreateBlockReason(row.Report.Callsign) is not null)
        {
            return false;
        }

        // A delayed rig poll must not replace a prepared frequency, a manual edit or the mode.
        _spotDraft = true;
        ClearRigSnapshotData();
        SelectedBandIndex = row.BandIndex;
        if (row.ModeIndex >= 0)
        {
            SelectedModeIndex = row.ModeIndex;
        }
        FrequencyMhz = row.Frequency;
        _frequencyManuallySet = true;
        Callsign = row.Report.Callsign;
        WorkedSites = sites;
        Spot.Status = status;
        return true;
    }
}

internal sealed partial class FullQsoCardViewModel
{
    internal bool PrepareSpot(LiveSpotRow row, string sites, string status)
    {
        if (IsEditingExisting || HasPendingCreate || IsSaving || _createFinished || _rejectedCreate is not null ||
            !string.IsNullOrWhiteSpace(WorkedCallsign) || !string.IsNullOrWhiteSpace(WorkedSites) ||
            _logger?.GetCreateBlockReason(row.Report.Callsign) is not null)
        {
            return false;
        }

        SelectedBand = ProtoEnumDisplay.ForBand(row.Report.Band);
        if (row.ModeIndex >= 0)
        {
            var mode = OperatorOptions.Modes[row.ModeIndex];
            var prior = OperatorOptions.Modes.FirstOrDefault(m =>
                ProtoEnumDisplay.ForMode(m.ProtoMode) == SelectedMode && (m.Submode ?? "") == Submode);
            if (RstSent == prior?.DefaultRst)
            {
                RstSent = mode.DefaultRst;
            }
            if (RstReceived == prior?.DefaultRst)
            {
                RstReceived = mode.DefaultRst;
            }
            SelectedMode = ProtoEnumDisplay.ForMode(mode.ProtoMode);
            Submode = mode.Submode ?? "";
        }
        FrequencyMhz = row.Frequency;
        WorkedCallsign = row.Report.Callsign;
        WorkedSites = sites;
        Spot.Status = status;
        return true;
    }
}
