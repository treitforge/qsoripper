using Avalonia.Controls;
using Avalonia.Data;
using Avalonia.Threading;
using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;
using QsoRipper.Gui.ViewModels;

namespace QsoRipper.Gui.Tests;

public sealed class RecentQsoItemViewModelTests
{
    [Fact]
    public void UnrepresentableLegacyFrequencyCannotWrapOrChangeOnEdit()
    {
#pragma warning disable CS0612
        var original = new QsoRecord
        {
            WorkedCallsign = "W1AW",
            Mode = Mode.Cw,
            Band = Band._20M,
            FrequencyKhz = ulong.MaxValue,
            UtcTimestamp = new Timestamp { Seconds = 1_767_225_599 },
        };
        var row = RecentQsoItemViewModel.FromQso(original);
        Assert.Equal("-", row.Frequency);
        row.Comment = "correction";
        Assert.True(row.TryBuildUpdatedQso(out var saved, out var error), error);
        Assert.Equal(ulong.MaxValue, saved!.FrequencyKhz);
        Assert.False(saved.HasFrequencyHz);
#pragma warning restore CS0612
    }

    [Fact]
    public void CommentOnlyEditPreservesExactFieldsAndOptionalPresence()
    {
        var original = new QsoRecord
        {
            LocalId = "legacy",
            WorkedCallsign = "W1AW/8",
            Band = Band._20M,
            Mode = Mode.Mfsk,
            Submode = "FT4",
            FrequencyHz = 7_100_123,
            WorkedGrid = "en80",
            WorkedGridUnverified = true,
            ContestId = " event ",
            WorkedCqZone = 0,
            WorkedItuZone = 0,
            WorkedDxcc = 0,
            UtcTimestamp = new Timestamp { Seconds = 1_767_225_599, Nanos = 123 },
            UtcEndTimestamp = new Timestamp { Seconds = 1_767_225_601, Nanos = 456 },
        };
        var row = RecentQsoItemViewModel.FromQso(original);
        row.Comment = "changed";
        Assert.True(row.TryBuildUpdatedQso(out var saved, out var error), error);
        original.Comment = "changed";
        Assert.Equal(original, saved);
    }

    [Fact]
    public void InlineEditChecksChangedBandAndTimeAndClearsStaleSubmode()
    {
        var row = RecentQsoItemViewModel.FromQso(new QsoRecord
        {
            WorkedCallsign = "W1AW",
            Band = Band._20M,
            Mode = Mode.Mfsk,
            Submode = "FT4",
            FrequencyHz = 14_075_000,
            UtcTimestamp = new Timestamp { Seconds = 1_767_225_599 },
        });
        row.Band = "40M";
        Assert.False(row.TryBuildUpdatedQso(out _, out var error));
        Assert.Contains("band", error, StringComparison.OrdinalIgnoreCase);
        row.Frequency = "7.025.001";
        row.UtcEndDisplay = "2025-12-31T22:42:00Z";
        Assert.False(row.TryBuildUpdatedQso(out _, out error));
        Assert.Contains("end", error, StringComparison.OrdinalIgnoreCase);
        row.UtcEndDisplay = "2026-01-01T00:04:00Z";
        row.Mode = "CW";
        Assert.True(row.TryBuildUpdatedQso(out var updated, out error), error);
        Assert.False(updated!.HasSubmode);
        Assert.Equal(7_025_001ul, updated.FrequencyHz);
    }

    [Fact]
    public void GridRstColumnsUseStructuredRstWhenRawIsMissing()
    {
        var item = RecentQsoItemViewModel.FromQso(new QsoRecord
        {
            LocalId = "qso-rst",
            WorkedCallsign = "PW5K",
            StationCallsign = "K7RND",
            UtcTimestamp = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 4, 20, 3, 30, 0, TimeSpan.Zero)),
            Band = Band._20M,
            Mode = Mode.Cw,
            RstSent = new RstReport { Readability = 5, Strength = 3, Tone = 9 },
            RstReceived = new RstReport { Readability = 5, Strength = 9, Tone = 9 },
        });

        Assert.Equal("539", item.RstSent);
        Assert.Equal("599", item.RstReceived);
        Assert.Equal("539/599", item.Rst);
    }

    [Fact]
    public void SortKeysTrackEditableFieldChanges()
    {
        var item = RecentQsoItemViewModel.FromQso(new QsoRecord
        {
            LocalId = "qso-1",
            WorkedCallsign = "W1AW",
            StationCallsign = "K7RND",
            UtcTimestamp = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 4, 13, 22, 15, 0, TimeSpan.Zero)),
            UtcEndTimestamp = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 4, 13, 22, 25, 0, TimeSpan.Zero)),
            Band = Band._20M,
            Mode = Mode.Cw,
            FrequencyHz = 14_025_000,
            WorkedDxcc = 291,
            RstSent = new RstReport { Raw = "59" },
            RstReceived = new RstReport { Raw = "57" },
        });

        item.UtcDisplay = "2026-04-14T01:02:03Z";
        item.Frequency = "14.250.570";
        item.Dxcc = "110";
        item.UtcEndDisplay = "2026-04-14T01:12:03Z";

        Assert.Equal(new DateTimeOffset(2026, 4, 14, 1, 2, 3, TimeSpan.Zero), item.UtcSortKey);
        Assert.Equal((ulong)14_250_570, item.FrequencySortKey);
        Assert.Equal((uint)110, item.DxccSortKey);
        Assert.Equal(new DateTimeOffset(2026, 4, 14, 1, 12, 3, TimeSpan.Zero), item.UtcEndSortKey);
    }

    [Fact]
    public void FrequencyDisplayPreservesSubKilohertzDigits()
    {
        var item = RecentQsoItemViewModel.FromQso(new QsoRecord
        {
            LocalId = "qso-frequency",
            WorkedCallsign = "W1AW",
            StationCallsign = "K7RND",
            FrequencyHz = 14_074_123,
        });

        Assert.Equal("14.074.123", item.Frequency);
        Assert.Equal((ulong)14_074_123, item.FrequencySortKey);
    }

    [Fact]
    public void RxWpmDisplayShowsValueWhenPresent()
    {
        var item = RecentQsoItemViewModel.FromQso(new QsoRecord
        {
            LocalId = "qso-wpm",
            WorkedCallsign = "K1ABC",
            StationCallsign = "K7RND",
            Mode = Mode.Cw,
            CwDecodeRxWpm = 22,
        });

        Assert.Equal("22", item.RxWpmDisplay);
        Assert.Equal((uint)22, item.RxWpmSortKey);
    }

    [Fact]
    public void RxWpmDisplayUsesEmDashWhenAbsent()
    {
        var item = RecentQsoItemViewModel.FromQso(new QsoRecord
        {
            LocalId = "qso-no-wpm",
            WorkedCallsign = "K2XYZ",
            StationCallsign = "K7RND",
            Mode = Mode.Cw,
        });

        Assert.Equal("\u2014", item.RxWpmDisplay);
        Assert.Equal((uint)0, item.RxWpmSortKey);
    }

    [Fact]
    public void AcceptSavedChangesRefreshesRxWpmDisplay()
    {
        var qso = new QsoRecord
        {
            LocalId = "qso-edit",
            WorkedCallsign = "W1AW",
            StationCallsign = "K7RND",
            Mode = Mode.Cw,
        };
        var item = RecentQsoItemViewModel.FromQso(qso);

        Assert.Equal("\u2014", item.RxWpmDisplay);

        var updated = qso.Clone();
        updated.CwDecodeRxWpm = 30;
        var raised = new List<string?>();
        item.PropertyChanged += (_, e) => raised.Add(e.PropertyName);

        item.AcceptSavedChanges(updated);

        Assert.Equal("30", item.RxWpmDisplay);
        Assert.Equal((uint)30, item.RxWpmSortKey);
        Assert.Contains(raised, name => string.IsNullOrEmpty(name));
    }

    [Fact]
    public void AcceptSavedChangesRefreshesAvaloniaBindings()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            var qso = new QsoRecord { WorkedCallsign = "W1AW" };
            var item = RecentQsoItemViewModel.FromQso(qso);
            var callsign = new TextBlock();
            var rxWpm = new TextBlock();
            callsign.Bind(TextBlock.TextProperty, new Binding(nameof(item.WorkedCallsign)) { Source = item });
            rxWpm.Bind(TextBlock.TextProperty, new Binding(nameof(item.RxWpmDisplay)) { Source = item });

            Assert.Equal("W1AW", callsign.Text);
            Assert.Equal("\u2014", rxWpm.Text);

            var updated = qso.Clone();
            updated.WorkedCallsign = "K1ABC";
            updated.CwDecodeRxWpm = 30;
            item.AcceptSavedChanges(updated);

            Assert.Equal("K1ABC", callsign.Text);
            Assert.Equal("30", rxWpm.Text);
        });
    }
}
