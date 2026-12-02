using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

public sealed class QsoLoggerEnrichmentTests
{
    [Theory]
    [InlineData("W1AW/8")]
    [InlineData("W1AW/P")]
    [InlineData("DX/W1AW")]
    public void SlashCallsignDoesNotReceiveLookupGrid(string callsign)
    {
        var qso = new QsoRecord { WorkedCallsign = callsign };
        QsoLoggerViewModel.EnrichFromLookup(qso, new CallsignRecord { Callsign = callsign, GridSquare = "FN31" });
        Assert.False(qso.HasWorkedGrid);
    }

    [Fact]
    public void LookupDoesNotReplaceManuallyEnteredGrid()
    {
        var qso = new QsoRecord { WorkedCallsign = "W1AW", WorkedGrid = "CN87" };
        QsoLoggerViewModel.EnrichFromLookup(qso, new CallsignRecord { Callsign = "W1AW", GridSquare = "FN31" });
        Assert.Equal("CN87", qso.WorkedGrid);
    }

    [Fact]
    public async Task ChangingCallsignClearsOldLookupBeforeLogging()
    {
        var engine = new CapturingEngineClient();
        var logger = new QsoLoggerViewModel(engine) { Callsign = "W1AAA" };
        logger.AcceptLookupRecord(new CallsignRecord { Callsign = "W1AAA", GridSquare = "FN31" });

        logger.Callsign = "W1BBB";
        await logger.LogQsoCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastLoggedQso);
        Assert.Equal("W1BBB", engine.LastLoggedQso.WorkedCallsign);
        Assert.False(engine.LastLoggedQso.HasWorkedGrid);
    }

    [Theory]
    [InlineData("invalid")]
    [InlineData("0")]
    [InlineData("-7")]
    [InlineData("79228162514264337593543950335")]
    public async Task InvalidFrequencyDoesNotSaveOrClearDraft(string frequency)
    {
        var engine = new CapturingEngineClient();
        var logger = new QsoLoggerViewModel(engine) { Callsign = "W1AW", FrequencyMhz = frequency };

        await logger.LogQsoCommand.ExecuteAsync(null);

        Assert.Null(engine.LastLoggedQso);
        Assert.Equal("W1AW", logger.Callsign);
        Assert.Equal(frequency, logger.FrequencyMhz);
        Assert.Contains("frequency", logger.LogStatusText, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public async Task BlankFrequencyRemainsOptional()
    {
        var engine = new CapturingEngineClient();
        var logger = new QsoLoggerViewModel(engine) { Callsign = "W1AW", FrequencyMhz = " " };

        await logger.LogQsoCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastLoggedQso);
        Assert.False(engine.LastLoggedQso.HasFrequencyHz);
    }

    [Fact]
    public async Task LogCompletionPreservesInputEnteredWhileSaveIsPending()
    {
        var engine = new FakeEngineClient { PendingLog = new TaskCompletionSource<LogQsoResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };

        var pending = logger.LogQsoCommand.ExecuteAsync(null);
        logger.Callsign = "K1NEXT";
        logger.Comment = "new draft";
        engine.PendingLog.SetResult(new LogQsoResponse { LocalId = "first" });
        await pending;

        Assert.Equal("K1NEXT", logger.Callsign);
        Assert.Equal("new draft", logger.Comment);
        Assert.True(logger.IsLogEnabled);
    }

    [Fact]
    public async Task LogCompletionPreservesRestartedIdenticalDraft()
    {
        var engine = new FakeEngineClient { PendingLog = new TaskCompletionSource<LogQsoResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        var pending = logger.LogQsoCommand.ExecuteAsync(null);

        logger.ClearCommand.Execute(null);
        logger.Callsign = "K1FIRST";
        engine.PendingLog.SetResult(new LogQsoResponse { LocalId = "first" });
        await pending;

        Assert.Equal("K1FIRST", logger.Callsign);
    }

    [Fact]
    public async Task FailedSaveDoesNotEnableLoggingAnEmptyNextDraft()
    {
        var engine = new FakeEngineClient { PendingLog = new TaskCompletionSource<LogQsoResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        var pending = logger.LogQsoCommand.ExecuteAsync(null);

        logger.ClearCommand.Execute(null);
        engine.PendingLog.SetException(new Grpc.Core.RpcException(
            new Grpc.Core.Status(Grpc.Core.StatusCode.Unavailable, "Unavailable")));
        await pending;

        Assert.Empty(logger.Callsign);
        Assert.False(logger.IsLogEnabled);
    }

    [Fact]
    public void EnrichFromLookupPopulatesAllAvailableFields()
    {
        var qso = new QsoRecord { WorkedCallsign = "N7DOE" };
        var record = new CallsignRecord
        {
            FirstName = "Harry",
            LastName = "Wong",
            GridSquare = "CN87",
            Country = "United States",
            DxccEntityId = 291,
            State = "WA",
            CqZone = 3,
            ItuZone = 7,
            County = "King",
            Iota = "NA-065",
            DxccContinent = "NA",
        };

        QsoLoggerViewModel.EnrichFromLookup(qso, record);

        Assert.Equal("Harry Wong", qso.WorkedOperatorName);
        Assert.Equal("CN87", qso.WorkedGrid);
        Assert.Equal("United States", qso.WorkedCountry);
        Assert.Equal(291u, qso.WorkedDxcc);
        Assert.Equal("WA", qso.WorkedState);
        Assert.Equal(3u, qso.WorkedCqZone);
        Assert.Equal(7u, qso.WorkedItuZone);
        Assert.Equal("King", qso.WorkedCounty);
        Assert.Equal("NA-065", qso.WorkedIota);
        Assert.Equal("NA", qso.WorkedContinent);
    }

    private sealed class CwSampleHarness : ICwWpmSampleSource
    {
        public bool IsRunning => false;
        public CwWpmSample? LatestSample { get; private set; }
        public CwLockState CurrentLockState { get; private set; } = CwLockState.Locked;
        public event EventHandler<CwWpmSample>? SampleReceived;
        public event EventHandler? StatusChanged;
#pragma warning disable CS0067 // unused in tests
        public event EventHandler<string>? RawLineReceived;
        public event EventHandler<CwLockState>? LockStateChanged;
#pragma warning restore CS0067
        public void Emit(CwWpmSample s)
        {
            LatestSample = s;
            SampleReceived?.Invoke(this, s);
        }
        public void Start(string? deviceOverride) => StatusChanged?.Invoke(this, EventArgs.Empty);
        public void MarkAnchorHeard() { }
        public void Stop() => StatusChanged?.Invoke(this, EventArgs.Empty);
        public void Dispose() { }
    }

    [Fact]
    public void EnrichFromCwDecoderFillsRxWpmForCwQsoWhenSamplesPresent()
    {
        using var src = new CwSampleHarness();
        using var agg = new CwQsoWpmAggregator(src, maxSampleHoldDuration: TimeSpan.FromSeconds(60));

        var start = new DateTimeOffset(2024, 6, 1, 12, 0, 0, TimeSpan.Zero);
        var end = start.AddSeconds(20);

        src.Emit(new CwWpmSample(start, 18.0, Epoch: 1));
        src.Emit(new CwWpmSample(start.AddSeconds(10), 22.0, Epoch: 1));

        var logger = new QsoLoggerViewModel(new FakeEngineClient(), agg);
        var qso = new QsoRecord { WorkedCallsign = "K7DOE", Mode = Mode.Cw };

        logger.EnrichFromCwDecoder(qso, start, end);

        // Time-weighted: (18*10 + 22*10)/20 = 20 ⇒ rounds to 20.
        Assert.True(qso.HasCwDecodeRxWpm);
        Assert.Equal(20u, qso.CwDecodeRxWpm);
    }

    [Fact]
    public void EnrichFromCwDecoderSkipsNonCwQso()
    {
        using var src = new CwSampleHarness();
        using var agg = new CwQsoWpmAggregator(src);
        src.Emit(new CwWpmSample(DateTimeOffset.UtcNow, 25.0, Epoch: 1));

        var logger = new QsoLoggerViewModel(new FakeEngineClient(), agg);
        var qso = new QsoRecord { WorkedCallsign = "K7DOE", Mode = Mode.Ssb };

        logger.EnrichFromCwDecoder(qso, DateTimeOffset.UtcNow.AddSeconds(-30), DateTimeOffset.UtcNow);

        Assert.False(qso.HasCwDecodeRxWpm);
    }

    [Fact]
    public void EnrichFromCwDecoderIsNoOpWhenAggregatorMissing()
    {
        var logger = new QsoLoggerViewModel(new FakeEngineClient());
        var qso = new QsoRecord { WorkedCallsign = "K7DOE", Mode = Mode.Cw };

        logger.EnrichFromCwDecoder(qso, DateTimeOffset.UtcNow.AddSeconds(-30), DateTimeOffset.UtcNow);

        Assert.False(qso.HasCwDecodeRxWpm);
    }

    [Fact]
    public void EnrichFromCwDecoderSkipsCwQsoWithoutSamples()
    {
        using var src = new CwSampleHarness();
        using var agg = new CwQsoWpmAggregator(src);

        var logger = new QsoLoggerViewModel(new FakeEngineClient(), agg);
        var qso = new QsoRecord { WorkedCallsign = "K7DOE", Mode = Mode.Cw };

        logger.EnrichFromCwDecoder(qso, DateTimeOffset.UtcNow.AddSeconds(-30), DateTimeOffset.UtcNow);

        Assert.False(qso.HasCwDecodeRxWpm);
    }

    [Fact]
    public void EnrichFromCwDecoderFillsTranscriptForCwQsoWhenFragmentsPresent()
    {
        using var src = new CwSampleHarness();
        using var transcriptAgg = new CwQsoTranscriptAggregator(src);

        var start = DateTimeOffset.UtcNow.AddSeconds(-2);

        transcriptAgg.IngestForTest("{\"type\":\"char\",\"ch\":\"C\"}");
        transcriptAgg.IngestForTest("{\"type\":\"char\",\"ch\":\"Q\"}");
        transcriptAgg.IngestForTest("{\"type\":\"word\"}");
        transcriptAgg.IngestForTest("{\"type\":\"char\",\"ch\":\"K\"}");

        var logger = new QsoLoggerViewModel(new FakeEngineClient(), cwWpmAggregator: null);
        logger.AttachCwTranscriptAggregator(transcriptAgg);

        var qso = new QsoRecord { WorkedCallsign = "K7DOE", Mode = Mode.Cw };

        logger.EnrichFromCwDecoder(qso, start, DateTimeOffset.UtcNow.AddSeconds(2));

        Assert.True(qso.HasCwDecodeTranscript);
        Assert.Equal("CQ K", qso.CwDecodeTranscript);
    }

    [Fact]
    public void EnrichFromCwDecoderPreservesOperatorTypedTranscript()
    {
        using var src = new CwSampleHarness();
        using var transcriptAgg = new CwQsoTranscriptAggregator(src);
        transcriptAgg.IngestForTest("{\"type\":\"char\",\"ch\":\"X\"}");

        var logger = new QsoLoggerViewModel(new FakeEngineClient(), cwWpmAggregator: null);
        logger.AttachCwTranscriptAggregator(transcriptAgg);

        var qso = new QsoRecord
        {
            WorkedCallsign = "K7DOE",
            Mode = Mode.Cw,
            CwDecodeTranscript = "operator typed",
        };

        logger.EnrichFromCwDecoder(qso, DateTimeOffset.UtcNow.AddSeconds(-2), DateTimeOffset.UtcNow.AddSeconds(2));

        Assert.Equal("operator typed", qso.CwDecodeTranscript);
    }

    [Fact]
    public void EnrichFromCwDecoderClearsCwFieldsWhenModeIsNotCw()
    {
        using var src = new CwSampleHarness();
        using var wpm = new CwQsoWpmAggregator(src);
        using var transcriptAgg = new CwQsoTranscriptAggregator(src);
        src.Emit(new CwWpmSample(DateTimeOffset.UtcNow, 25.0, Epoch: 1));
        transcriptAgg.IngestForTest("{\"type\":\"char\",\"ch\":\"Y\"}");

        var logger = new QsoLoggerViewModel(new FakeEngineClient(), wpm);
        logger.AttachCwTranscriptAggregator(transcriptAgg);

        var qso = new QsoRecord
        {
            WorkedCallsign = "K7DOE",
            Mode = Mode.Ssb,
            CwDecodeRxWpm = 30,
            CwDecodeTranscript = "stale auto-fill",
        };

        logger.EnrichFromCwDecoder(qso, DateTimeOffset.UtcNow.AddSeconds(-30), DateTimeOffset.UtcNow);

        Assert.False(qso.HasCwDecodeRxWpm);
        Assert.False(qso.HasCwDecodeTranscript);
    }

    [Fact]
    public void EnrichFromCwDecoderTranscriptIsNoOpWhenAggregatorMissing()
    {
        var logger = new QsoLoggerViewModel(new FakeEngineClient());
        var qso = new QsoRecord { WorkedCallsign = "K7DOE", Mode = Mode.Cw };

        logger.EnrichFromCwDecoder(qso, DateTimeOffset.UtcNow.AddSeconds(-30), DateTimeOffset.UtcNow);

        Assert.False(qso.HasCwDecodeTranscript);
    }

    [Fact]
    public void EnrichFromCwDecoderFillsBothWpmAndTranscriptForCwQso()
    {
        using var src = new CwSampleHarness();
        using var wpm = new CwQsoWpmAggregator(src, maxSampleHoldDuration: TimeSpan.FromSeconds(60));
        using var transcriptAgg = new CwQsoTranscriptAggregator(src);

        var start = new DateTimeOffset(2024, 6, 1, 12, 0, 0, TimeSpan.Zero);
        var end = start.AddSeconds(20);

        src.Emit(new CwWpmSample(start, 24.0, Epoch: 1));
        src.Emit(new CwWpmSample(start.AddSeconds(10), 24.0, Epoch: 1));
        transcriptAgg.IngestForTest("{\"type\":\"char\",\"ch\":\"R\"}");

        var logger = new QsoLoggerViewModel(new FakeEngineClient(), wpm);
        logger.AttachCwTranscriptAggregator(transcriptAgg);

        var qso = new QsoRecord { WorkedCallsign = "K7DOE", Mode = Mode.Cw };
        logger.EnrichFromCwDecoder(qso, start, end);

        // wpm aggregator queries on a window in the past; transcript
        // aggregator timestamps fragments at ingest-time using
        // DateTimeOffset.UtcNow, so use a wide window for transcript here
        // by re-running with a wide window:
        logger.EnrichFromCwDecoder(qso, DateTimeOffset.UtcNow.AddSeconds(-5), DateTimeOffset.UtcNow.AddSeconds(5));

        Assert.True(qso.HasCwDecodeRxWpm);
        Assert.Equal(24u, qso.CwDecodeRxWpm);
        Assert.Equal("R", qso.CwDecodeTranscript);
    }

    [Fact]
    public void EnrichFromLookupWithNullRecordLeavesQsoUnchanged()
    {
        var qso = new QsoRecord { WorkedCallsign = "W1AW" };

        QsoLoggerViewModel.EnrichFromLookup(qso, null);

        Assert.False(qso.HasWorkedOperatorName);
        Assert.False(qso.HasWorkedGrid);
        Assert.False(qso.HasWorkedCountry);
    }

    [Fact]
    public void EnrichFromLookupWithPartialRecordSetsOnlyAvailableFields()
    {
        var qso = new QsoRecord { WorkedCallsign = "VK3ABC" };
        var record = new CallsignRecord
        {
            FirstName = "Jane",
            Country = "Australia",
        };

        QsoLoggerViewModel.EnrichFromLookup(qso, record);

        Assert.Equal("Jane", qso.WorkedOperatorName);
        Assert.Equal("Australia", qso.WorkedCountry);
        Assert.False(qso.HasWorkedGrid);
        Assert.False(qso.HasWorkedState);
        Assert.Equal(0u, qso.WorkedDxcc);
    }

    [Fact]
    public void AcceptLookupRecordUpdatesDisplayFieldsWhenCallsignMatches()
    {
        var engine = new FakeEngineClient();
        var logger = new QsoLoggerViewModel(engine);
        logger.Callsign = "KD9SU";

        var record = new CallsignRecord
        {
            Callsign = "KD9SU",
            FirstName = "Richard",
            LastName = "Smith",
            GridSquare = "EN52",
            Country = "United States",
        };

        logger.AcceptLookupRecord(record);

        Assert.Equal("Richard Smith", logger.LookupName);
        Assert.Equal("EN52", logger.LookupGrid);
        Assert.Equal("United States", logger.LookupCountry);
    }

    [Fact]
    public void AcceptLookupRecordIgnoresMismatchedCallsign()
    {
        var engine = new FakeEngineClient();
        var logger = new QsoLoggerViewModel(engine);
        logger.Callsign = "W1AW";

        var record = new CallsignRecord
        {
            Callsign = "KD9SU",
            FirstName = "Richard",
            GridSquare = "EN52",
        };

        logger.AcceptLookupRecord(record);

        Assert.Equal(string.Empty, logger.LookupName);
        Assert.Equal(string.Empty, logger.LookupGrid);
    }

    [Fact]
    public async Task ManualLoggingKeepsBandModeAndFrequencyForNextQso()
    {
        var engine = new CapturingEngineClient();
        var logger = new QsoLoggerViewModel(engine);
        logger.SelectedBandIndex = OperatorOptions.FindBandIndex(Band._40M);
        logger.SelectedModeIndex = OperatorOptions.FindModeIndex(Mode.Cw, null);
        logger.FrequencyMhz = "7.031.250";
        logger.NotifyFrequencyManuallySet();
        logger.RstSent = "579";
        logger.NotifyRstManuallySet();
        logger.Callsign = "W1AW";
        logger.Comment = "first contact";

        await logger.LogQsoCommand.ExecuteAsync(null);

        Assert.Equal(Band._40M, logger.SelectedBand.ProtoBand);
        Assert.Equal(Mode.Cw, logger.SelectedMode.ProtoMode);
        Assert.Equal("7.031.250", logger.FrequencyMhz);
        Assert.Equal("599", logger.RstSent);
        Assert.Empty(logger.Comment);
        Assert.Empty(logger.Callsign);

        logger.Callsign = "K1ABC";
        await logger.LogQsoCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastLoggedQso);
        Assert.Equal(Band._40M, engine.LastLoggedQso.Band);
        Assert.Equal(Mode.Cw, engine.LastLoggedQso.Mode);
        Assert.Equal(7_031_250ul, engine.LastLoggedQso.FrequencyHz);
    }

    [Fact]
    public async Task RigSnapshotCanUpdateOperatingSettingsAfterLogging()
    {
        var engine = new CapturingEngineClient();
        var logger = new QsoLoggerViewModel(engine);
        logger.SelectedBandIndex = OperatorOptions.FindBandIndex(Band._40M);
        logger.SelectedModeIndex = OperatorOptions.FindModeIndex(Mode.Cw, null);
        logger.FrequencyMhz = "7.031.250";
        logger.NotifyFrequencyManuallySet();
        logger.Callsign = "W1AW";

        await logger.LogQsoCommand.ExecuteAsync(null);
        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            FrequencyHz = 14_250_000,
            Band = Band._20M,
            Mode = Mode.Ssb,
        });

        Assert.Equal(Band._20M, logger.SelectedBand.ProtoBand);
        Assert.Equal(Mode.Ssb, logger.SelectedMode.ProtoMode);
        Assert.Equal("14.250.000", logger.FrequencyMhz);
        Assert.Equal("59", logger.RstSent);
    }

    [Fact]
    public async Task RigSnapshotsTrackActiveContactAndOverrideEarlierManualSettings()
    {
        var engine = new CapturingEngineClient();
        var logger = new QsoLoggerViewModel(engine);
        logger.CycleBandForwardCommand.Execute(null);
        logger.CycleModeForwardCommand.Execute(null);
        logger.FrequencyMhz = "7.031.250";
        logger.NotifyFrequencyManuallySet();
        logger.Callsign = "K1TST";
        logger.AcknowledgeQsoStartCommand.Execute(null);

        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            Band = Band._20M,
            Mode = Mode.Ft8,
            FrequencyHz = 14_074_123,
            FrequencyRxHz = 14_075_000,
            BandRx = Band._20M,
            TxPowerWatts = 25,
        });

        await logger.LogQsoCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastLoggedQso);
        Assert.Equal(Band._20M, engine.LastLoggedQso.Band);
        Assert.Equal(Mode.Ft8, engine.LastLoggedQso.Mode);
        Assert.Equal(14_074_123ul, engine.LastLoggedQso.FrequencyHz);
        Assert.Equal(14_075_000ul, engine.LastLoggedQso.FrequencyRxHz);
        Assert.Equal(Band._20M, engine.LastLoggedQso.BandRx);
        Assert.Equal("25", engine.LastLoggedQso.TxPower);
    }

    [Theory]
    [InlineData(false, "599")]
    [InlineData(true, "579")]
    public void RigModeChangesApplyDefaultReportsUnlessManuallyEdited(bool customReport, string expected)
    {
        var logger = new QsoLoggerViewModel(new FakeEngineClient()) { Callsign = "K1TST" };
        if (customReport)
        {
            logger.RstSent = "579";
            logger.NotifyRstManuallySet();
        }

        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            Band = Band._40M,
            Mode = Mode.Cw,
            FrequencyHz = 7_025_000,
        });

        Assert.Equal(expected, logger.RstSent);
    }

    [Fact]
    public async Task IncompleteUnsupportedAndDisconnectedRigSnapshotsLeavePreviousTupleIntact()
    {
        var engine = new CapturingEngineClient();
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TST" };
        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            Band = Band._20M,
            Mode = Mode.Cw,
            FrequencyHz = 14_025_000,
            FrequencyRxHz = 14_026_000,
            BandRx = Band._20M,
        });

        logger.ApplyRigSnapshot(new RigSnapshot { Status = RigConnectionStatus.Connected, Band = Band._40M, Mode = Mode.Cw });
        logger.ApplyRigSnapshot(new RigSnapshot { Status = RigConnectionStatus.Connected, Band = Band._40M, FrequencyHz = 7_025_000 });
        logger.ApplyRigSnapshot(new RigSnapshot { Status = RigConnectionStatus.Connected, Band = Band._40M, Mode = Mode.Mfsk, Submode = "OTHER", FrequencyHz = 7_025_000 });
        logger.ApplyRigSnapshot(new RigSnapshot { Status = RigConnectionStatus.Connected, Band = Band._4M, Mode = Mode.Cw, FrequencyHz = 70_100_000 });
        logger.ApplyRigSnapshot(new RigSnapshot { Status = RigConnectionStatus.Disconnected, Band = Band._40M, Mode = Mode.Cw, FrequencyHz = 7_025_000 });

        await logger.LogQsoCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastLoggedQso);
        Assert.Equal(Band._20M, engine.LastLoggedQso.Band);
        Assert.Equal(Mode.Cw, engine.LastLoggedQso.Mode);
        Assert.Equal(14_025_000ul, engine.LastLoggedQso.FrequencyHz);
        Assert.Equal(14_026_000ul, engine.LastLoggedQso.FrequencyRxHz);
        Assert.Equal(Band._20M, engine.LastLoggedQso.BandRx);
    }

    [Fact]
    public void RigSnapshotsDoNotChangeAnOpenHistoricalQsoCard()
    {
        var engine = new FakeEngineClient();
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TST" };
        using var card = FullQsoCardViewModel.ForEdit(engine, new QsoRecord
        {
            LocalId = "historical",
            WorkedCallsign = "W1TST",
            Band = Band._40M,
            Mode = Mode.Cw,
            FrequencyHz = 7_025_123,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
        });
        var band = card.SelectedBand;
        var mode = card.SelectedMode;
        var frequency = card.FrequencyMhz;

        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            Band = Band._20M,
            Mode = Mode.Ft8,
            FrequencyHz = 14_074_000,
        });

        Assert.Equal(band, card.SelectedBand);
        Assert.Equal(mode, card.SelectedMode);
        Assert.Equal(frequency, card.FrequencyMhz);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task PendingSaveKeepsCapturedRigValuesAndPreservesOnlyOperatorEdits(bool editDraft)
    {
        var engine = new FakeEngineClient { PendingLog = new TaskCompletionSource<LogQsoResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TST" };
        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            Band = Band._20M,
            Mode = Mode.Cw,
            FrequencyHz = 14_025_000,
            FrequencyRxHz = 14_026_000,
        });
        var pending = logger.LogQsoCommand.ExecuteAsync(null);
        if (editDraft)
        {
            logger.Comment = "new draft";
        }
        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            Band = Band._40M,
            Mode = Mode.Ssb,
            FrequencyHz = 7_150_000,
            FrequencyRxHz = 7_151_000,
        });
        engine.PendingLog.SetResult(new LogQsoResponse { LocalId = "first" });
        await pending;

        Assert.NotNull(engine.LastLoggedQso);
        Assert.Equal(Band._20M, engine.LastLoggedQso.Band);
        Assert.Equal(Mode.Cw, engine.LastLoggedQso.Mode);
        Assert.Equal(14_025_000ul, engine.LastLoggedQso.FrequencyHz);
        Assert.Equal(14_026_000ul, engine.LastLoggedQso.FrequencyRxHz);
        Assert.Equal(editDraft ? "K1TST" : string.Empty, logger.Callsign);
        Assert.Equal(editDraft ? "new draft" : string.Empty, logger.Comment);
        Assert.Equal(Band._40M, logger.SelectedBand.ProtoBand);
        Assert.Equal("7.150.000", logger.FrequencyMhz);
    }

    [Fact]
    public async Task ClearingRigDataKeepsManualOperatingSettingsWithoutSplitData()
    {
        var engine = new CapturingEngineClient();
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TST" };
        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            Band = Band._20M,
            Mode = Mode.Cw,
            FrequencyHz = 14_025_000,
            FrequencyRxHz = 14_026_000,
            BandRx = Band._20M,
            TxPowerWatts = 50,
        });
        logger.ClearRigSnapshotData();
        logger.FrequencyMhz = "14.030.000";
        logger.NotifyFrequencyManuallySet();

        await logger.LogQsoCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastLoggedQso);
        Assert.Equal(14_030_000ul, engine.LastLoggedQso.FrequencyHz);
        Assert.False(engine.LastLoggedQso.HasFrequencyRxHz);
        Assert.Equal(Band.Unspecified, engine.LastLoggedQso.BandRx);
        Assert.False(engine.LastLoggedQso.HasTxPower);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task TurningRigOffDuringSavePreservesOnlyOperatorEdits(bool editDraft)
    {
        var engine = new FakeEngineClient { PendingLog = new TaskCompletionSource<LogQsoResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TST" };
        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            Band = Band._20M,
            Mode = Mode.Cw,
            FrequencyHz = 14_025_000,
            FrequencyRxHz = 14_026_000,
            BandRx = Band._20M,
            TxPowerWatts = 50,
        });
        var pending = logger.LogQsoCommand.ExecuteAsync(null);
        if (editDraft)
        {
            logger.Comment = "new draft";
        }
        logger.ClearRigSnapshotData();
        engine.PendingLog.SetResult(new LogQsoResponse { LocalId = "first" });
        await pending;

        Assert.NotNull(engine.LastLoggedQso);
        Assert.Equal(14_026_000ul, engine.LastLoggedQso.FrequencyRxHz);
        Assert.Equal("50", engine.LastLoggedQso.TxPower);
        Assert.Equal(editDraft ? "K1TST" : string.Empty, logger.Callsign);
        Assert.Equal(editDraft ? "new draft" : string.Empty, logger.Comment);
    }

    [Fact]
    public async Task LogQsoAsyncIncludesNotesAndContestFields()
    {
        var engine = new CapturingEngineClient();
        var logger = new QsoLoggerViewModel(engine);
        logger.Callsign = "W1AW";
        logger.Notes = "Worked on 20m dipole";
        logger.ContestId = "CQWW-CW";
        logger.ExchangeSent = "599 05";
        logger.Comment = "Strong signal";

        await logger.LogQsoCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastLoggedQso);
        Assert.Equal("W1AW", engine.LastLoggedQso!.WorkedCallsign);
        Assert.Equal("Worked on 20m dipole", engine.LastLoggedQso.Notes);
        Assert.Equal("CQWW-CW", engine.LastLoggedQso.ContestId);
        Assert.Equal("599 05", engine.LastLoggedQso.ExchangeSent);
        Assert.Equal("Strong signal", engine.LastLoggedQso.Comment);
    }

    [Fact]
    public async Task LogQsoAsyncOmitsBlankNotesAndContestFields()
    {
        var engine = new CapturingEngineClient();
        var logger = new QsoLoggerViewModel(engine);
        logger.Callsign = "VK3ABC";
        // Leave Notes, ContestId, ExchangeSent at their defaults (empty)

        await logger.LogQsoCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastLoggedQso);
        Assert.False(engine.LastLoggedQso!.HasNotes);
        Assert.False(engine.LastLoggedQso.HasContestId);
        Assert.False(engine.LastLoggedQso.HasExchangeSent);
    }

    [Fact]
    public async Task LogQsoAsyncIncludesRigDerivedSplitFrequencyAndPower()
    {
        var engine = new CapturingEngineClient();
        var logger = new QsoLoggerViewModel(engine);
        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            FrequencyHz = 14_250_000,
            Band = Band._20M,
            Mode = Mode.Cw,
            FrequencyRxHz = 14_074_000,
            BandRx = Band._20M,
            TxPowerWatts = 50.125,
        });
        logger.Callsign = "W1AW";

        await logger.LogQsoCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastLoggedQso);
        Assert.Equal(14_250_000ul, engine.LastLoggedQso!.FrequencyHz);
        Assert.Equal(14_074_000ul, engine.LastLoggedQso.FrequencyRxHz);
        Assert.Equal(Band._20M, engine.LastLoggedQso.BandRx);
        Assert.Equal("50.125", engine.LastLoggedQso.TxPower);
    }

    [Fact]
    public void CallsignSetterNormalizesTypedInputToUppercase()
    {
        var engine = new FakeEngineClient();
        var logger = new QsoLoggerViewModel(engine);

        logger.Callsign = "w1aw/p";

        Assert.Equal("W1AW/P", logger.Callsign);
        Assert.True(logger.IsLogEnabled);
    }

    [Fact]
    public async Task LogQsoCommandLeavesUtcEndTimestampNullWithoutF7()
    {
        var engine = new FakeEngineClient();
        var logger = new QsoLoggerViewModel(engine)
        {
            Callsign = "KW5CW",
        };

        await logger.LogQsoCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastLoggedQso);
        Assert.NotNull(engine.LastLoggedQso!.UtcTimestamp);
        // The duration timer is no longer auto-started — operator must press
        // F7 to acknowledge a real QSO. Without F7, no end timestamp is set.
        Assert.Null(engine.LastLoggedQso.UtcEndTimestamp);
    }

    [Fact]
    public async Task LogQsoCommandPopulatesUtcEndTimestampAfterF7()
    {
        var engine = new FakeEngineClient();
        var logger = new QsoLoggerViewModel(engine)
        {
            Callsign = "KW5CW",
        };

        // F7: operator acknowledges the QSO is underway, starting the
        // duration timer.
        logger.AcknowledgeQsoStartCommand.Execute(null);
        await logger.LogQsoCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastLoggedQso);
        Assert.NotNull(engine.LastLoggedQso!.UtcTimestamp);
        Assert.NotNull(engine.LastLoggedQso.UtcEndTimestamp);
        Assert.True(
            engine.LastLoggedQso.UtcEndTimestamp.ToDateTimeOffset()
            >= engine.LastLoggedQso.UtcTimestamp.ToDateTimeOffset());
    }

    private sealed class FakeEngineClient : IEngineClient
    {
        public QsoRecord? LastLoggedQso { get; private set; }
        public TaskCompletionSource<LogQsoResponse>? PendingLog { get; set; }

        public Task<GetSetupWizardStateResponse> GetWizardStateAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<ValidateSetupStepResponse> ValidateStepAsync(ValidateSetupStepRequest request, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<TestQrzCredentialsResponse> TestQrzCredentialsAsync(string username, string password, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<SaveSetupResponse> SaveSetupAsync(SaveSetupRequest request, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetSetupStatusResponse> GetSetupStatusAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<TestQrzLogbookCredentialsResponse> TestQrzLogbookCredentialsAsync(string apiKey, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<IReadOnlyList<QsoRecord>> ListQsosAsync(CancellationToken ct = default) =>
            Task.FromResult<IReadOnlyList<QsoRecord>>([]);

        public Task<UpdateQsoResponse> UpdateQsoAsync(QsoRecord qso, bool syncToQrz = false, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<SyncWithQrzResponse> SyncWithQrzAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetSyncStatusResponse> GetSyncStatusAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<LookupResponse> LookupCallsignAsync(string callsign, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<DeleteQsoResponse> DeleteQsoAsync(string localId, bool deleteFromQrz = false, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<LogQsoResponse> LogQsoAsync(QsoRecord qso, bool syncToQrz = false, CancellationToken ct = default)
        {
            LastLoggedQso = qso.Clone();
            return PendingLog?.Task ?? Task.FromResult(new LogQsoResponse { LocalId = "logged-qso" });
        }

        public Task<GetRigSnapshotResponse> GetRigSnapshotAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetRigStatusResponse> GetRigStatusAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetCurrentSpaceWeatherResponse> GetCurrentSpaceWeatherAsync(CancellationToken ct = default) => throw new NotImplementedException();
        public Task<ComputeGreatCircleResponse> ComputeGreatCircleAsync(ComputeGreatCircleRequest request, CancellationToken ct = default) => throw new NotImplementedException();
        public Task<GetActiveStationContextResponse> GetActiveStationContextAsync(CancellationToken ct = default) => throw new NotImplementedException();
        public Task<PurgeDeletedQsosResponse> PurgeDeletedQsosAsync(IReadOnlyList<string>? localIds = null, Timestamp? olderThan = null, bool includePendingRemoteDeletes = false, CancellationToken ct = default) => throw new NotImplementedException();
    }

    private sealed class CapturingEngineClient : IEngineClient
    {
        public QsoRecord? LastLoggedQso { get; private set; }

        public Task<LogQsoResponse> LogQsoAsync(QsoRecord qso, bool syncToQrz = false, CancellationToken ct = default)
        {
            LastLoggedQso = qso;
            return Task.FromResult(new LogQsoResponse { LocalId = "test-id" });
        }

        public Task<GetSetupWizardStateResponse> GetWizardStateAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<ValidateSetupStepResponse> ValidateStepAsync(ValidateSetupStepRequest request, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<TestQrzCredentialsResponse> TestQrzCredentialsAsync(string username, string password, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<SaveSetupResponse> SaveSetupAsync(SaveSetupRequest request, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetSetupStatusResponse> GetSetupStatusAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<TestQrzLogbookCredentialsResponse> TestQrzLogbookCredentialsAsync(string apiKey, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<IReadOnlyList<QsoRecord>> ListQsosAsync(CancellationToken ct = default) =>
            Task.FromResult<IReadOnlyList<QsoRecord>>([]);

        public Task<UpdateQsoResponse> UpdateQsoAsync(QsoRecord qso, bool syncToQrz = false, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<SyncWithQrzResponse> SyncWithQrzAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetSyncStatusResponse> GetSyncStatusAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<LookupResponse> LookupCallsignAsync(string callsign, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<DeleteQsoResponse> DeleteQsoAsync(string localId, bool deleteFromQrz = false, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetRigSnapshotResponse> GetRigSnapshotAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetRigStatusResponse> GetRigStatusAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetCurrentSpaceWeatherResponse> GetCurrentSpaceWeatherAsync(CancellationToken ct = default) => throw new NotImplementedException();
        public Task<ComputeGreatCircleResponse> ComputeGreatCircleAsync(ComputeGreatCircleRequest request, CancellationToken ct = default) => throw new NotImplementedException();
        public Task<GetActiveStationContextResponse> GetActiveStationContextAsync(CancellationToken ct = default) => throw new NotImplementedException();
        public Task<PurgeDeletedQsosResponse> PurgeDeletedQsosAsync(IReadOnlyList<string>? localIds = null, Timestamp? olderThan = null, bool includePendingRemoteDeletes = false, CancellationToken ct = default) => throw new NotImplementedException();
    }
}
