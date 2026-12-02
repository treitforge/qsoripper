using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Services;
using Xunit.Sdk;

namespace QsoRipper.Gui.Tests;

public sealed class FullQsoCardViewModelTests
{
    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task ChangingWorkedCallsignPreservesExplicitOrDerivedOperator(bool explicitOperator)
    {
        var engine = new RecordingEngineClient();
        var original = new QsoRecord
        {
            LocalId = "operator",
            WorkedCallsign = "W1AW",
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Band = Band._20M,
            Mode = Mode.Ssb,
        };
        if (explicitOperator)
        {
            original.WorkedOperatorCallsign = "K1OP";
        }
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        card.WorkedCallsign = "K1ABC";
        Assert.Equal(explicitOperator ? "K1OP" : "K1ABC", card.WorkedOperatorCallsign);

        await card.SaveCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastUpdatedQso);
        if (explicitOperator)
        {
            Assert.Equal("K1OP", engine.LastUpdatedQso.WorkedOperatorCallsign);
        }
        else
        {
            Assert.False(engine.LastUpdatedQso.HasWorkedOperatorCallsign);
        }
    }

    [Fact]
    public async Task HistoricalGridEqualToLookupSurvivesCallsignChange()
    {
        var engine = new RecordingEngineClient();
        engine.LookupResponsesByCallsign["W1AW"] = LookupWithGrid("W1AW", "FN31");
        var card = FullQsoCardViewModel.ForEdit(engine, new QsoRecord
        {
            LocalId = "historical",
            WorkedCallsign = "W1AW",
            WorkedGrid = "FN31",
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Band = Band._20M,
            Mode = Mode.Ssb,
        });
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        card.WorkedCallsign = "K1ABC";
        await card.SaveCommand.ExecuteAsync(null);
        Assert.NotNull(engine.LastUpdatedQso);
        Assert.Equal("FN31", engine.LastUpdatedQso.WorkedGrid);
    }

    [Fact]
    public async Task ChangedCallsignImmediatelyClearsOnlyLookupOwnedFields()
    {
        var engine = new RecordingEngineClient();
        engine.LookupResponsesByCallsign["W1AW"] = LookupWithGrid("W1AW", "FN31");
        var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine) { Callsign = "W1AW" });
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        Assert.Equal("FN31", card.WorkedGrid);
        card.WorkedCallsign = "K1ABC";
        Assert.Empty(card.WorkedGrid);
        await card.SaveCommand.ExecuteAsync(null);
        Assert.NotNull(engine.LastLoggedQso);
        Assert.False(engine.LastLoggedQso.HasWorkedGrid);
    }

    [Fact]
    public async Task ManuallyClearedLookupGridIsNotRestored()
    {
        var engine = new RecordingEngineClient();
        engine.LookupResponsesByCallsign["W1AW"] = LookupWithGrid("W1AW", "FN31");
        var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine) { Callsign = "W1AW" });
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        card.WorkedGrid = string.Empty;
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        Assert.Empty(card.WorkedGrid);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task ObsoleteManualLookupDoesNotChangeNewCallsign(bool fails)
    {
        var engine = new RecordingEngineClient();
        var pending = new TaskCompletionSource<LookupResponse>(TaskCreationOptions.RunContinuationsAsynchronously);
        engine.PendingLookups["W1AW"] = pending;
        var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine) { Callsign = "W1AW" });
        var lookup = card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        card.WorkedCallsign = "K1ABC";
        if (fails)
        {
            pending.SetException(new InvalidOperationException("old error"));
        }
        else
        {
            pending.SetResult(LookupWithGrid("W1AW", "FN31"));
        }
        await lookup;
        Assert.Empty(card.WorkedGrid);
        Assert.DoesNotContain("old error", card.LookupStatusText, StringComparison.Ordinal);
    }

    private static LookupResponse LookupWithGrid(string callsign, string grid) => new()
    {
        Result = new LookupResult { State = LookupState.Found, Record = new CallsignRecord { Callsign = callsign, GridSquare = grid } },
    };

    [Fact]
    public async Task UnrelatedEditPreservesLossyDisplayedFields()
    {
        var engine = new RecordingEngineClient();
        var sent = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 7, 11, 2, 24, 37, TimeSpan.Zero).AddTicks(1234567));
        var received = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 7, 12, 2, 25, 42, TimeSpan.Zero).AddTicks(7654321));
        var original = new QsoRecord
        {
            LocalId = "lossy",
            WorkedCallsign = "W1AW",
            StationCallsign = "K7RND",
            UtcTimestamp = sent,
            QslSentDate = sent,
            QslReceivedDate = received,
            Band = Band._20M,
            Mode = Mode.Ssb,
            RstSent = new RstReport { Readability = 5 },
            RstReceived = new RstReport { Raw = "-10", Readability = 1 },
            Notes = "  note with spaces  ",
            CwDecodeTranscript = "  transcript  ",
            WorkedOperatorName = "  Name  ",
            QslSentStatus = (QslStatus)999,
        };
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        card.Comment = "updated";

        await card.SaveCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastUpdatedQso);
        Assert.Equal(sent, engine.LastUpdatedQso.QslSentDate);
        Assert.Equal(received, engine.LastUpdatedQso.QslReceivedDate);
        Assert.Equal(original.RstSent, engine.LastUpdatedQso.RstSent);
        Assert.Equal(original.RstReceived, engine.LastUpdatedQso.RstReceived);
        Assert.Equal(original.Notes, engine.LastUpdatedQso.Notes);
        Assert.Equal(original.CwDecodeTranscript, engine.LastUpdatedQso.CwDecodeTranscript);
        Assert.Equal(original.WorkedOperatorName, engine.LastUpdatedQso.WorkedOperatorName);
        Assert.False(engine.LastUpdatedQso.HasWorkedOperatorCallsign);
        Assert.Equal((QslStatus)999, engine.LastUpdatedQso.QslSentStatus);
    }

    [Theory]
    [InlineData("abc")]
    [InlineData("0")]
    [InlineData("-1")]
    [InlineData("4294967296")]
    public async Task InvalidCwSpeedDoesNotSave(string speed)
    {
        var engine = new RecordingEngineClient();
        var original = new QsoRecord
        {
            LocalId = "speed",
            WorkedCallsign = "W1AW",
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Band = Band._20M,
            Mode = Mode.Cw,
            CwDecodeRxWpm = 20,
        };
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        card.CwDecodeRxWpmText = speed;
        await card.SaveCommand.ExecuteAsync(null);

        Assert.Null(engine.LastUpdatedQso);
        Assert.Contains("CW", card.StatusText, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public async Task UnrelatedEditPreservesUnknownBandAndMode()
    {
        var engine = new RecordingEngineClient();
        var card = FullQsoCardViewModel.ForEdit(engine, new QsoRecord
        {
            LocalId = "unknown",
            WorkedCallsign = "W1AW",
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Band = (Band)999,
            Mode = (Mode)998,
        });
        card.Comment = "updated";
        await card.SaveCommand.ExecuteAsync(null);
        Assert.NotNull(engine.LastUpdatedQso);
        Assert.Equal((Band)999, engine.LastUpdatedQso.Band);
        Assert.Equal((Mode)998, engine.LastUpdatedQso.Mode);
    }

    [Theory]
    [InlineData("  hello  ")]
    [InlineData("hello\nworld")]
    [InlineData("hello\nOTHER=value")]
    public async Task SavingUnrelatedEditPreservesExtraFieldValues(string value)
    {
        var engine = new RecordingEngineClient();
        var original = new QsoRecord
        {
            LocalId = "extra-fields",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            Band = Band._20M,
            Mode = Mode.Ssb,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
        };
        original.ExtraFields["APP_TEST"] = value;
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        card.Comment = "updated";

        await card.SaveCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastUpdatedQso);
        Assert.Equal(value, engine.LastUpdatedQso.ExtraFields["APP_TEST"]);
        Assert.Single(engine.LastUpdatedQso.ExtraFields);
    }

    [Fact]
    public async Task ChangingModeClearsTheUnchangedOldSubmode()
    {
        var engine = new RecordingEngineClient();
        var card = FullQsoCardViewModel.ForEdit(engine, new QsoRecord
        {
            LocalId = "submode",
            WorkedCallsign = "W1AW",
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Band = Band._20M,
            Mode = Mode.Mfsk,
            Submode = "FT4",
        });
        card.SelectedMode = "SSB";
        await card.SaveCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastUpdatedQso);
        Assert.Equal(Mode.Ssb, engine.LastUpdatedQso.Mode);
        Assert.False(engine.LastUpdatedQso.HasSubmode);
    }

    [Theory]
    [InlineData("W1AW/8")]
    [InlineData("W1AW/P")]
    [InlineData("DX/W1AW")]
    public void NewCardDoesNotAutoFillSlashCallsignGrid(string callsign)
    {
        var engine = new RecordingEngineClient();
        var logger = new QsoLoggerViewModel(engine) { Callsign = callsign };
        logger.AcceptLookupRecord(new CallsignRecord { Callsign = callsign, GridSquare = "FN31" });
        var card = FullQsoCardViewModel.ForNew(engine, logger);

        Assert.Empty(card.WorkedGrid);
    }

    [Fact]
    public async Task SavingUnrelatedEditPreservesTimestampPrecision()
    {
        var engine = new RecordingEngineClient();
        var start = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 7, 11, 2, 24, 37, TimeSpan.Zero).AddTicks(1234567));
        var end = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 7, 11, 2, 25, 42, TimeSpan.Zero).AddTicks(7654321));
        var card = FullQsoCardViewModel.ForEdit(engine, new QsoRecord
        {
            LocalId = "precision",
            WorkedCallsign = "W1AW",
            StationCallsign = "K7RND",
            UtcTimestamp = start,
            UtcEndTimestamp = end,
            Band = Band._20M,
            Mode = Mode.Ssb,
        });

        card.Comment = "Updated";
        await card.SaveCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastUpdatedQso);
        Assert.Equal(start, engine.LastUpdatedQso.UtcTimestamp);
        Assert.Equal(end, engine.LastUpdatedQso.UtcEndTimestamp);
    }

    [Fact]
    public async Task SaveCommandLogsNewQsoFromLoggerSeed()
    {
        var engine = new RecordingEngineClient();
        var logger = new QsoLoggerViewModel(engine)
        {
            Callsign = "kd9su",
            FrequencyMhz = "14.074.123",
            Notes = "Portable op",
            Comment = "Loud signal",
            ContestId = "ARRL-FD",
            ExchangeSent = "1D OR",
        };

        logger.AcceptLookupRecord(new CallsignRecord
        {
            Callsign = "KD9SU",
            FirstName = "Richard",
            LastName = "Smith",
            GridSquare = "EN52",
            DxccCountryName = "United States",
            State = "IL",
        });

        var card = FullQsoCardViewModel.ForNew(engine, logger);
        card.StationCallsign = "K7RND";
        card.SelectedBand = "20M";
        card.SelectedMode = "CW";
        card.RstSent = "599";
        card.RstReceived = "579";
        card.ExtraFieldsText = "MYFLAG=Y";

        await card.SaveCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastLoggedQso);
        var qso = engine.LastLoggedQso!;
        Assert.Equal("KD9SU", qso.WorkedCallsign);
        Assert.Equal("K7RND", qso.StationCallsign);
        Assert.Equal(Band._20M, qso.Band);
        Assert.Equal(Mode.Cw, qso.Mode);
        Assert.Equal(14_074_123UL, qso.FrequencyHz);
        Assert.Equal("Richard Smith", qso.WorkedOperatorName);
        Assert.Equal("EN52", qso.WorkedGrid);
        Assert.Equal("United States", qso.WorkedCountry);
        Assert.Equal("1D OR", qso.ExchangeSent);
        Assert.Equal("Y", qso.ExtraFields["MYFLAG"]);
        Assert.Equal("logged-qso", card.LocalId);
        Assert.Equal(string.Empty, logger.Callsign);
        Assert.Equal("Logged KD9SU.", logger.LogStatusText);
    }

    [Fact]
    public void ForNewSeedsWorkedOperatorCallsignFromLoggerCallsign()
    {
        var engine = new RecordingEngineClient();
        var logger = new QsoLoggerViewModel(engine)
        {
            Callsign = "n0call",
        };

        var card = FullQsoCardViewModel.ForNew(engine, logger);

        Assert.Equal("N0CALL", card.WorkedOperatorCallsign);
    }

    [Fact]
    public void ForEditPreservesSubKilohertzFrequencyDigits()
    {
        var engine = new RecordingEngineClient();
        var card = FullQsoCardViewModel.ForEdit(
            engine,
            new QsoRecord
            {
                WorkedCallsign = "W1AW",
                StationCallsign = "K7RND",
                FrequencyHz = 28_075_730,
            });

        Assert.Equal("28.075.730", card.FrequencyMhz);
    }

    [Fact]
    public async Task SaveCommandPreservesSignedDigitalReportsDuringEnrichmentEdit()
    {
        var engine = new RecordingEngineClient();
        var existing = new QsoRecord
        {
            LocalId = "qso-ft8",
            WorkedCallsign = "AE7XI",
            StationCallsign = "KC7AVA",
            UtcTimestamp = Timestamp.FromDateTimeOffset(
                new DateTimeOffset(2026, 7, 11, 2, 24, 0, TimeSpan.Zero)),
            Band = Band._80M,
            Mode = Mode.Ft8,
            RstSent = new RstReport { Raw = "+11" },
            RstReceived = new RstReport { Raw = "-10" },
        };

        var card = FullQsoCardViewModel.ForEdit(engine, existing);

        Assert.Equal("+11", card.RstSent);
        Assert.Equal("-10", card.RstReceived);

        card.WorkedOperatorName = "MIKE A TREIT, JR";
        await card.SaveCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastUpdatedQso);
        Assert.Equal("+11", engine.LastUpdatedQso!.RstSent.Raw);
        Assert.Equal("-10", engine.LastUpdatedQso.RstReceived.Raw);
    }

    [Fact]
    public void ForNewMapsLoggerBandAndModeToCardOptions()
    {
        var engine = new RecordingEngineClient();
        var logger = new QsoLoggerViewModel(engine)
        {
            SelectedBandIndex = OperatorOptions.FindBandIndex(Band._40M),
            SelectedModeIndex = OperatorOptions.FindModeIndex(Mode.Mfsk, "FT4"),
        };

        var card = FullQsoCardViewModel.ForNew(engine, logger);

        Assert.Equal("40M", card.SelectedBand);
        Assert.Contains(card.SelectedBand, card.BandOptions);
        Assert.Equal("MFSK", card.SelectedMode);
        Assert.Contains(card.SelectedMode, card.ModeOptions);
        Assert.Equal("FT4", card.Submode);
    }

    [Fact]
    public void WorkedCallsignUpdatesWorkedOperatorCallsignWhileAutoSeeded()
    {
        var engine = new RecordingEngineClient();
        var logger = new QsoLoggerViewModel(engine);
        var card = FullQsoCardViewModel.ForNew(engine, logger);

        card.WorkedCallsign = "k9xyz";

        Assert.Equal("K9XYZ", card.WorkedCallsign);
        Assert.Equal("K9XYZ", card.WorkedOperatorCallsign);
    }

    [Fact]
    public void ForNewSeedsStationSnapshotFromActiveProfile()
    {
        var engine = new RecordingEngineClient();
        var logger = new QsoLoggerViewModel(engine);
        var profile = new StationProfile
        {
            StationCallsign = "K7RND",
            OperatorCallsign = "N7OP",
            Grid = "CN85",
            Country = "United States",
            ArrlSection = "WWA",
            CqZone = 3,
        };

        var card = FullQsoCardViewModel.ForNew(engine, logger, profile);

        Assert.Equal("K7RND", card.StationCallsign);
        Assert.Equal("K7RND", card.SnapshotStationCallsign);
        Assert.Equal("N7OP", card.SnapshotOperatorCallsign);
        Assert.Equal("CN85", card.SnapshotGrid);
        Assert.Equal("United States", card.SnapshotCountry);
        Assert.Equal("WWA", card.SnapshotArrlSection);
        Assert.Equal("3", card.SnapshotCqZone);
        Assert.True(card.ShowAdvancedStationFields);
    }

    [Fact]
    public async Task SaveCommandUpdatesExistingQsoAndClearsOptionalFields()
    {
        var engine = new RecordingEngineClient();
        var existing = new QsoRecord
        {
            LocalId = "qso-1",
            WorkedCallsign = "W1AW",
            StationCallsign = "K7RND",
            UtcTimestamp = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 4, 19, 22, 15, 0, TimeSpan.Zero)),
            Band = Band._20M,
            Mode = Mode.Ssb,
            Notes = "Old note",
            Comment = "Old comment",
            QslSentStatus = QslStatus.No,
            SyncStatus = SyncStatus.Modified,
        };
        existing.ExtraFields["OLD"] = "1";

        var card = FullQsoCardViewModel.ForEdit(engine, existing);
        card.SelectedMode = "CW";
        card.RstSent = "599";
        card.RstReceived = "589";
        card.SelectedQslSentStatus = "Yes";
        card.QslSentDateText = "2026-04-19";
        card.Notes = string.Empty;
        card.Comment = "Updated";
        card.ExtraFieldsText = "OLD=2\nNEW=3";

        await card.SaveCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastUpdatedQso);
        var updated = engine.LastUpdatedQso!;
        Assert.Equal("qso-1", updated.LocalId);
        Assert.Equal(Mode.Cw, updated.Mode);
        Assert.Equal(QslStatus.Yes, updated.QslSentStatus);
        Assert.NotNull(updated.QslSentDate);
        Assert.False(updated.HasNotes);
        Assert.Equal("Updated", updated.Comment);
        Assert.Equal("2", updated.ExtraFields["OLD"]);
        Assert.Equal("3", updated.ExtraFields["NEW"]);
    }

    [Fact]
    public async Task SaveCommandKeepsCardOpenWhenUpdateFails()
    {
        var engine = new RecordingEngineClient
        {
            UpdateResponse = new UpdateQsoResponse
            {
                Success = false,
                Error = "QSO 'qso-1' was not found.",
            },
        };
        var existing = new QsoRecord
        {
            LocalId = "qso-1",
            WorkedCallsign = "F6BCW",
            StationCallsign = "K7RND",
            UtcTimestamp = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 5, 26, 4, 15, 0, TimeSpan.Zero)),
            Band = Band._20M,
            Mode = Mode.Cw,
        };

        var card = FullQsoCardViewModel.ForEdit(engine, existing);
        var savedRaised = false;
        var closeRaised = false;
        card.Saved += (_, _) => savedRaised = true;
        card.CloseRequested += (_, _) => closeRaised = true;
        card.Comment = "Edited in advanced panel";

        await card.SaveCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastUpdatedQso);
        Assert.Contains("Update failed", card.StatusText, StringComparison.Ordinal);
        Assert.Contains("not found", card.StatusText, StringComparison.OrdinalIgnoreCase);
        Assert.False(savedRaised);
        Assert.False(closeRaised);
    }

    [Fact]
    public async Task OpenQsoCardCommandUsesSelectedGridQsoForEdit()
    {
        var engine = new RecordingEngineClient
        {
            RecentQsos =
            [
                new QsoRecord
                {
                    LocalId = "grid-qso",
                    WorkedCallsign = "N0CALL",
                    StationCallsign = "K7RND",
                    UtcTimestamp = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 4, 19, 23, 0, 0, TimeSpan.Zero)),
                    Band = Band._40M,
                    Mode = Mode.Cw,
                },
            ],
        };

        using var viewModel = new MainWindowViewModel(engine);
        await viewModel.RecentQsos.RefreshAsync();
        viewModel.FocusGridCommand.Execute(null);

        viewModel.OpenQsoCardCommand.Execute(null);

        Assert.NotNull(viewModel.FullQsoCard);
        var card = viewModel.FullQsoCard!;
        Assert.True(card.IsEditingExisting);
        Assert.Equal("N0CALL", card.WorkedCallsign);
    }

    [Fact]
    public async Task OpenQsoCardCommandUsesSelectedGridQsoAfterFocusGridClearsLoggerFocus()
    {
        var engine = new RecordingEngineClient
        {
            RecentQsos =
            [
                new QsoRecord
                {
                    LocalId = "grid-qso",
                    WorkedCallsign = "N0CALL",
                    StationCallsign = "K7RND",
                    UtcTimestamp = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 4, 19, 23, 0, 0, TimeSpan.Zero)),
                    Band = Band._40M,
                    Mode = Mode.Cw,
                },
            ],
        };

        using var viewModel = new MainWindowViewModel(engine);
        await viewModel.RecentQsos.RefreshAsync();
        viewModel.IsLoggerFocused = true;

        viewModel.FocusGridCommand.Execute(null);
        viewModel.OpenQsoCardCommand.Execute(null);

        Assert.NotNull(viewModel.FullQsoCard);
        var card = viewModel.FullQsoCard!;
        Assert.True(card.IsEditingExisting);
        Assert.Equal("N0CALL", card.WorkedCallsign);
    }

    [Fact]
    public async Task LookupWorkedCallsignCommandAppliesLookupRecord()
    {
        var engine = new RecordingEngineClient
        {
            LookupResponse = new LookupResponse
            {
                Result = new LookupResult
                {
                    State = LookupState.Found,
                    LookupLatencyMs = 12,
                    Record = new CallsignRecord
                    {
                        Callsign = "W1AW",
                        FirstName = "Hiram",
                        LastName = "Maxim",
                        GridSquare = "FN31",
                        DxccCountryName = "United States",
                        State = "CT",
                    },
                },
            },
        };
        var logger = new QsoLoggerViewModel(engine)
        {
            Callsign = "w1aw",
        };
        var card = FullQsoCardViewModel.ForNew(engine, logger);
        card.WorkedOperatorCallsign = string.Empty;
        card.WorkedOperatorName = string.Empty;
        card.WorkedGrid = string.Empty;
        card.WorkedCountry = string.Empty;
        card.WorkedState = string.Empty;

        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);

        Assert.Equal("W1AW", engine.LastLookupCallsign);
        Assert.Empty(card.WorkedOperatorCallsign);
        Assert.Equal("Hiram Maxim", card.WorkedOperatorName);
        Assert.Equal("FN31", card.WorkedGrid);
        Assert.Equal("United States", card.WorkedCountry);
        Assert.Equal("CT", card.WorkedState);
        Assert.Equal("Loaded W1AW in 12 ms.", card.LookupStatusText);
    }

    [Fact]
    public async Task WorkedCallsignAutoLookupAppliesLookupRecord()
    {
        var engine = new RecordingEngineClient();
        engine.LookupResponsesByCallsign["W1AW"] = new LookupResponse
        {
            Result = new LookupResult
            {
                State = LookupState.Found,
                Record = new CallsignRecord
                {
                    Callsign = "W1AW",
                    FirstName = "Hiram",
                    LastName = "Maxim",
                    GridSquare = "FN31",
                    Country = "United States",
                    State = "CT",
                },
            },
        };

        var logger = new QsoLoggerViewModel(engine);
        var card = FullQsoCardViewModel.ForNew(engine, logger);
        card.LookupDebounceDelay = TimeSpan.Zero;

        card.WorkedCallsign = "w1aw";

        await WaitUntilAsync(() => card.WorkedOperatorName == "Hiram Maxim", TimeSpan.FromSeconds(1));

        Assert.Equal("W1AW", engine.LastLookupCallsign);
        Assert.Equal("W1AW", card.WorkedOperatorCallsign);
        Assert.Equal("FN31", card.WorkedGrid);
        Assert.Equal("United States", card.WorkedCountry);
        Assert.Equal("CT", card.WorkedState);
        Assert.Equal(string.Empty, card.LookupStatusText);
    }

    [Fact]
    public async Task WorkedCallsignAutoLookupRefreshesFieldsWhenCallsignChanges()
    {
        var engine = new RecordingEngineClient();
        engine.LookupResponsesByCallsign["W1AW"] = new LookupResponse
        {
            Result = new LookupResult
            {
                State = LookupState.Found,
                Record = new CallsignRecord
                {
                    Callsign = "W1AW",
                    FirstName = "Hiram",
                    LastName = "Maxim",
                    GridSquare = "FN31",
                    Country = "United States",
                    State = "CT",
                },
            },
        };
        engine.LookupResponsesByCallsign["K7ABC"] = new LookupResponse
        {
            Result = new LookupResult
            {
                State = LookupState.Found,
                Record = new CallsignRecord
                {
                    Callsign = "K7ABC",
                    FirstName = "Alice",
                    LastName = "Smith",
                    GridSquare = "CN87",
                    Country = "United States",
                    State = "WA",
                },
            },
        };

        var logger = new QsoLoggerViewModel(engine);
        var card = FullQsoCardViewModel.ForNew(engine, logger);
        card.LookupDebounceDelay = TimeSpan.Zero;

        card.WorkedCallsign = "W1AW";
        await WaitUntilAsync(() => card.WorkedOperatorName == "Hiram Maxim", TimeSpan.FromSeconds(1));

        card.WorkedCallsign = "K7ABC";
        await WaitUntilAsync(() => card.WorkedOperatorName == "Alice Smith", TimeSpan.FromSeconds(1));

        Assert.Equal("K7ABC", engine.LastLookupCallsign);
        Assert.Equal("K7ABC", card.WorkedOperatorCallsign);
        Assert.Equal("CN87", card.WorkedGrid);
        Assert.Equal("WA", card.WorkedState);
    }

    [Fact]
    public void CwTranscriptSummaryReportsNoDataWhenBothFieldsEmpty()
    {
        var engine = new RecordingEngineClient();
        var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine));

        Assert.False(card.HasCwTranscriptContent);
        Assert.Equal("No CW decoder data captured.", card.CwTranscriptSummary);
        Assert.Equal(string.Empty, card.CwTranscriptPreview);
        Assert.Equal("CW decoder (RX)", card.CwTranscriptSourceBadge);
    }

    [Fact]
    public void CwTranscriptSummaryCombinesWpmAndCharCount()
    {
        var engine = new RecordingEngineClient();
        var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine));

        card.CwDecodeRxWpmText = "23";
        card.CwDecodeTranscript = "CQ CQ DE K7RND";

        Assert.True(card.HasCwTranscriptContent);
        Assert.Equal("23 WPM \u00B7 14 chars", card.CwTranscriptSummary);
        Assert.Equal("CW decoder (RX) \u00B7 23 WPM", card.CwTranscriptSourceBadge);
        Assert.Equal("CQ CQ DE K7RND", card.CwTranscriptPreview);
    }

    [Fact]
    public void CwTranscriptPreviewCollapsesNewlinesAndTruncates()
    {
        var engine = new RecordingEngineClient();
        var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine));

        card.CwDecodeTranscript = string.Concat("line1\r\nline2 ", new string('x', 200));

        var preview = card.CwTranscriptPreview;
        Assert.Equal(80, preview.Length);
        Assert.EndsWith("\u2026", preview, StringComparison.Ordinal);
        Assert.DoesNotContain('\n', preview);
        Assert.DoesNotContain('\r', preview);
    }

    [Fact]
    public void ShowTranscriptTabCommandSelectsTranscriptTab()
    {
        var engine = new RecordingEngineClient();
        var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine));

        Assert.Equal(0, card.SelectedTabIndex);
        card.ShowTranscriptTabCommand.Execute(null);
        Assert.Equal(5, card.SelectedTabIndex);
    }

    [Fact]
    public void EditingCwTranscriptRaisesSummaryAndPreviewChangeNotifications()
    {
        var engine = new RecordingEngineClient();
        var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine));
        var raised = new List<string?>();
        card.PropertyChanged += (_, e) => raised.Add(e.PropertyName);

        card.CwDecodeTranscript = "TEST";

        Assert.Contains(nameof(FullQsoCardViewModel.CwTranscriptSummary), raised);
        Assert.Contains(nameof(FullQsoCardViewModel.CwTranscriptPreview), raised);
        Assert.Contains(nameof(FullQsoCardViewModel.HasCwTranscriptContent), raised);
    }

    private static async Task WaitUntilAsync(Func<bool> predicate, TimeSpan timeout)
    {
        var deadline = DateTime.UtcNow + timeout;
        while (DateTime.UtcNow < deadline)
        {
            if (predicate())
            {
                return;
            }

            await Task.Delay(10);
        }

        throw new XunitException("Condition was not satisfied before the timeout elapsed.");
    }

    private sealed class RecordingEngineClient : IEngineClient
    {
        public QsoRecord? LastLoggedQso { get; private set; }

        public QsoRecord? LastUpdatedQso { get; private set; }

        public IReadOnlyList<QsoRecord> RecentQsos { get; init; } = [];

        public LookupResponse LookupResponse { get; init; } = new()
        {
            Result = new LookupResult
            {
                State = LookupState.NotFound,
            },
        };

        public string? LastLookupCallsign { get; private set; }

        public Dictionary<string, LookupResponse> LookupResponsesByCallsign { get; } =
            new(StringComparer.OrdinalIgnoreCase);
        public Dictionary<string, TaskCompletionSource<LookupResponse>> PendingLookups { get; } =
            new(StringComparer.OrdinalIgnoreCase);

        public UpdateQsoResponse UpdateResponse { get; init; } = new UpdateQsoResponse { Success = true };

        public Task<GetSetupWizardStateResponse> GetWizardStateAsync(CancellationToken ct = default) =>
            Task.FromResult(new GetSetupWizardStateResponse());

        public Task<ValidateSetupStepResponse> ValidateStepAsync(ValidateSetupStepRequest request, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<TestQrzCredentialsResponse> TestQrzCredentialsAsync(string username, string password, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<SaveSetupResponse> SaveSetupAsync(SaveSetupRequest request, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetSetupStatusResponse> GetSetupStatusAsync(CancellationToken ct = default) =>
            Task.FromResult(new GetSetupStatusResponse
            {
                Status = new SetupStatus
                {
                    SetupComplete = true,
                    IsFirstRun = false,
                },
            });

        public Task<TestQrzLogbookCredentialsResponse> TestQrzLogbookCredentialsAsync(string apiKey, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<IReadOnlyList<QsoRecord>> ListQsosAsync(CancellationToken ct = default) =>
            Task.FromResult(RecentQsos);

        public Task<UpdateQsoResponse> UpdateQsoAsync(QsoRecord qso, bool syncToQrz = false, CancellationToken ct = default)
        {
            LastUpdatedQso = qso.Clone();
            return Task.FromResult(UpdateResponse);
        }

        public Task<SyncWithQrzResponse> SyncWithQrzAsync(CancellationToken ct = default) =>
            Task.FromResult(new SyncWithQrzResponse());

        public Task<GetSyncStatusResponse> GetSyncStatusAsync(CancellationToken ct = default) =>
            Task.FromResult(new GetSyncStatusResponse());

        public Task<LookupResponse> LookupCallsignAsync(string callsign, CancellationToken ct = default)
        {
            LastLookupCallsign = callsign;

            if (PendingLookups.TryGetValue(callsign, out var pending))
            {
                return pending.Task;
            }

            if (LookupResponsesByCallsign.TryGetValue(callsign, out var response))
            {
                return Task.FromResult(response);
            }

            return Task.FromResult(LookupResponse);
        }

        public Task<DeleteQsoResponse> DeleteQsoAsync(string localId, bool deleteFromQrz = false, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<LogQsoResponse> LogQsoAsync(QsoRecord qso, bool syncToQrz = false, CancellationToken ct = default)
        {
            LastLoggedQso = qso.Clone();
            return Task.FromResult(new LogQsoResponse { LocalId = "logged-qso" });
        }

        public Task<GetRigSnapshotResponse> GetRigSnapshotAsync(CancellationToken ct = default) =>
            Task.FromResult(new GetRigSnapshotResponse());

        public Task<GetRigStatusResponse> GetRigStatusAsync(CancellationToken ct = default) =>
            Task.FromResult(new GetRigStatusResponse());

        public Task<GetCurrentSpaceWeatherResponse> GetCurrentSpaceWeatherAsync(CancellationToken ct = default) =>
            Task.FromResult(new GetCurrentSpaceWeatherResponse());
        public Task<ComputeGreatCircleResponse> ComputeGreatCircleAsync(ComputeGreatCircleRequest request, CancellationToken ct = default) => throw new NotImplementedException();
        public Task<GetActiveStationContextResponse> GetActiveStationContextAsync(CancellationToken ct = default) => throw new NotImplementedException();
        public Task<PurgeDeletedQsosResponse> PurgeDeletedQsosAsync(IReadOnlyList<string>? localIds = null, Timestamp? olderThan = null, bool includePendingRemoteDeletes = false, CancellationToken ct = default) => throw new NotImplementedException();
    }
}
