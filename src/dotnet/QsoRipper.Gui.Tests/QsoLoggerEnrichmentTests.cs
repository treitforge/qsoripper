using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

public sealed class QsoLoggerEnrichmentTests
{
    [Fact]
    public async Task WrongBandKeepsDraftAndSkipsPendingSaveUntilCorrected()
    {
        var engine = new FakeEngineClient();
        var logger = new QsoLoggerViewModel(engine)
        {
            Callsign = "W1AW",
            SelectedBandIndex = OperatorOptions.FindBandIndex(Band._20M),
            FrequencyMhz = "7.100.123",
        };
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Empty(engine.OnceRequests);
        Assert.Empty(logger.PendingQsos);
        Assert.Equal("W1AW", logger.Callsign);
        Assert.Equal("7.100.123", logger.FrequencyMhz);
        Assert.Contains("band", logger.LogStatusText, StringComparison.OrdinalIgnoreCase);
        logger.FrequencyMhz = "14.100.123";
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Equal(14_100_123ul, Assert.Single(engine.OnceRequests).Qso.FrequencyHz);
    }

    [Fact]
    public async Task RejectedCreateRetainsDraftAndAllowsCorrection()
    {
        var engine = new FakeEngineClient
        {
            OnceResponseOverride = new LogQsoOnceResponse { Disposition = LogQsoOnceDisposition.Rejected },
        };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TEST", Comment = "original" };
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Single(logger.PendingQsos, item => item.IsRejected);
        Assert.Equal("REJECTED", logger.PendingQsoText);
        Assert.False(logger.RetryPendingQsoCommand.CanExecute(null));
        Assert.Equal("K1TEST", logger.Callsign);
        Assert.Contains("validation", logger.LogStatusText, StringComparison.OrdinalIgnoreCase);
        logger.Comment = "corrected";
        engine.OnceResponseOverride = null;
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Equal(2, engine.OnceRequests.Count);
        Assert.NotEqual(engine.OnceRequests[0].OperationId, engine.OnceRequests[1].OperationId);
        Assert.Equal("corrected", engine.OnceRequests[1].Qso.Comment);
        Assert.Empty(logger.PendingQsos);
    }

    [Fact]
    public async Task RecoveredRejectedDraftCanBeRestoredWithoutDiscardingOtherDrafts()
    {
        var directory = Path.Combine(Path.GetTempPath(), "qsoripper-rejected-test-" + Guid.NewGuid().ToString("N"));
        try
        {
            var engine = new FakeEngineClient
            {
                OnceResponseOverride = new LogQsoOnceResponse { Disposition = LogQsoOnceDisposition.Rejected },
            };
            var store = new PendingQsoOperations(engine, directory);
            var original = new QsoRecord
            {
                WorkedCallsign = "K1OLD",
                Band = Band._20M,
                Mode = Mode.Cw,
                UtcTimestamp = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 7, 11, 2, 24, 37, TimeSpan.Zero).AddTicks(1234567)),
                Comment = "old draft",
                ExtraFields = { ["APP_TEST"] = "line 1\nline 2" },
            };
            await store.SubmitAsync(original);
            engine.OnceResponseOverride = null;
            engine.PendingLog = new TaskCompletionSource<LogQsoResponse>();
            engine.PendingLog.SetException(new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.Unavailable, "test")));
            await Assert.ThrowsAsync<Grpc.Core.RpcException>(() => store.SubmitAsync(new QsoRecord { WorkedCallsign = "K2PENDING" }));

            var recovered = new PendingQsoOperations(engine, directory);
            Assert.Equal(2, recovered.Pending.Count);
            var rejected = Assert.Single(recovered.Pending, item => item.IsRejected);
            Assert.Equal(original, rejected.Request.Qso);
            var logger = new QsoLoggerViewModel(engine, null, recovered) { Callsign = "K3DRAFT", SelectedPendingQso = rejected };
            FullQsoCardViewModel? card = null;
            logger.RestoreRejectedDraft = operation =>
            {
                card = FullQsoCardViewModel.ForRestoredNew(engine, logger, operation);
                return true;
            };
            logger.RestoreRejectedQsoCommand.Execute(null);
            Assert.NotNull(card);
            Assert.Equal(2, recovered.Pending.Count);
            card.CloseCommand.Execute(null);
            Assert.Equal(original, Assert.Single(new PendingQsoOperations(engine, directory).Pending, item => item.IsRejected).Request.Qso);
            logger.RestoreRejectedQsoCommand.Execute(null);
            Assert.NotNull(card);
            engine.PendingLog = null;
            await card.SaveCommand.ExecuteAsync(null);
            Assert.Equal("K2PENDING", Assert.Single(new PendingQsoOperations(engine, directory).Pending).Request.Qso.WorkedCallsign);
            Assert.Equal(original.UtcTimestamp, engine.OnceRequests.Last().Qso.UtcTimestamp);
            Assert.Equal("line 1\nline 2", engine.OnceRequests.Last().Qso.ExtraFields["APP_TEST"]);
            Assert.Equal("K3DRAFT", logger.Callsign);
        }
        finally
        {
            if (Directory.Exists(directory))
            {
                Directory.Delete(directory, recursive: true);
            }
        }
    }

    [Fact]
    public async Task RejectedDraftDiscardRequiresConfirmation()
    {
        var engine = new FakeEngineClient { OnceResponseOverride = new LogQsoOnceResponse { Disposition = LogQsoOnceDisposition.Rejected } };
        var store = new PendingQsoOperations(engine);
        await store.SubmitAsync(new QsoRecord { WorkedCallsign = "K1OLD" });
        var logger = new QsoLoggerViewModel(engine, null, store);
        logger.DiscardRejectedQsoCommand.Execute(null);
        Assert.Single(store.Pending);
        Assert.True(logger.ConfirmDiscardRejected);
        logger.DiscardRejectedQsoCommand.Execute(null);
        Assert.Empty(store.Pending);
    }

    [Theory]
    [InlineData(0)]
    [InlineData(1)]
    [InlineData(2)]
    [InlineData(3)]
    public async Task MalformedRejectedResponseKeepsPendingOperation(int variant)
    {
        var response = new LogQsoOnceResponse { Disposition = LogQsoOnceDisposition.Rejected };
        switch (variant)
        {
            case 0:
                response.LocalId = "9a8ec6aa-c36c-4e72-bd16-6a378508e7fa";
                break;
            case 1:
                response.QsoState = LogQsoOnceQsoState.Active;
                break;
            case 2:
                response.QrzSyncState = LogQsoOnceSyncState.Unknown;
                break;
            case 3:
                response.QrzSyncError = "unexpected";
                break;
        }
        var engine = new FakeEngineClient { OnceResponseOverride = response };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TEST" };
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Single(logger.PendingQsos);
        Assert.Contains("UNKNOWN", logger.LogStatusText, StringComparison.Ordinal);
    }
    [Fact]
    public async Task PendingSaveSurvivesRestartAndRejectsDifferentLogbook()
    {
        var directory = Path.Combine(Path.GetTempPath(), "qsoripper-pending-test-" + Guid.NewGuid().ToString("N"));
        try
        {
            var engine = new FakeEngineClient { PendingLog = new TaskCompletionSource<LogQsoResponse>() };
            var store = new PendingQsoOperations(engine, directory);
            var qso = new QsoRecord { WorkedCallsign = "K1TEST", UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow) };
            var attempt = store.SubmitAsync(qso);
            engine.PendingLog.SetException(new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.Unavailable, "test")));
            await Assert.ThrowsAsync<Grpc.Core.RpcException>(() => attempt);
            var original = Assert.Single(engine.OnceRequests).Clone();
            qso.WorkedCallsign = "CHANGED";

            var recovered = new PendingQsoOperations(engine, directory);
            var pending = Assert.Single(recovered.Pending);
            engine.LogbookId = "different";
            await Assert.ThrowsAsync<InvalidOperationException>(() => recovered.RetryAsync(pending));
            Assert.Single(engine.OnceRequests);
            engine.LogbookId = "test-logbook";
            engine.PendingLog = null;
            await recovered.RetryAsync(pending);
            Assert.Equal(original, engine.OnceRequests[1]);
            Assert.Empty(recovered.Pending);
            Assert.Empty(Directory.GetFiles(directory, "*.pending"));
        }
        finally
        {
            if (Directory.Exists(directory))
            {
                Directory.Delete(directory, recursive: true);
            }
        }
    }

    [Theory]
    [InlineData(false, false)]
    [InlineData(false, true)]
    [InlineData(true, false)]
    [InlineData(true, true)]
    public async Task RetryAfterRigPollClearsOnlyTheOriginalDraft(bool editDraft, bool disconnect)
    {
        var engine = new FakeEngineClient { PendingLog = new TaskCompletionSource<LogQsoResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TST" };
        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            Band = Band._20M,
            Mode = Mode.Ssb,
            FrequencyHz = 14_225_000,
            FrequencyRxHz = 14_226_000,
        });
        var attempt = logger.LogQsoCommand.ExecuteAsync(null);
        engine.PendingLog.SetException(new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.Unavailable, "test")));
        await attempt;
        if (editDraft)
        {
            logger.Comment = "new draft";
        }
        if (disconnect)
        {
            logger.ClearRigSnapshotData();
        }
        else
        {
            logger.ApplyRigSnapshot(new RigSnapshot
            {
                Status = RigConnectionStatus.Connected,
                Band = Band._40M,
                Mode = Mode.Cw,
                FrequencyHz = 7_025_000,
            });
        }
        engine.PendingLog = null;
        await logger.RetryPendingQsoCommand.ExecuteAsync(null);
        Assert.Empty(logger.PendingQsos);
        Assert.Equal(engine.OnceRequests[0], engine.OnceRequests[1]);
        Assert.Equal(editDraft ? "K1TST" : string.Empty, logger.Callsign);
        Assert.Equal(editDraft ? "new draft" : string.Empty, logger.Comment);
        Assert.Equal(disconnect ? "14.225.000" : "7.025.000", logger.FrequencyMhz);
        if (!editDraft)
        {
            await logger.LogQsoCommand.ExecuteAsync(null);
        }
        Assert.Equal(2, engine.OnceRequests.Count);
    }

    [Fact]
    public async Task ModifiedUnresolvedDraftCannotCreateAnotherQso()
    {
        var engine = new FakeEngineClient { PendingLog = new TaskCompletionSource<LogQsoResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TEST" };
        var attempt = logger.LogQsoCommand.ExecuteAsync(null);
        engine.PendingLog.SetException(new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.Unavailable, "test")));
        await attempt;
        logger.Comment = "later edit";
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Single(engine.OnceRequests);
        Assert.Contains("pending", logger.LogStatusText, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void MalformedPendingFileIsReportedAndValidFilesRemainAccessible()
    {
        var directory = Path.Combine(Path.GetTempPath(), "qsoripper-pending-test-" + Guid.NewGuid().ToString("N"));
        CreatePrivateDirectory(directory);
        try
        {
            WritePrivateFile(Path.Combine(directory, "invalid.pending"), []);
            var id = Guid.NewGuid().ToString("D");
            var request = new LogQsoOnceRequest { OperationId = id, ExpectedLogbookId = "test-logbook", Qso = new QsoRecord { WorkedCallsign = "K1OK" } };
            WritePrivateFile(Path.Combine(directory, id + ".pending"), Google.Protobuf.MessageExtensions.ToByteArray(request));
            var store = new PendingQsoOperations(new FakeEngineClient(), directory);
            Assert.True(store.LoadError);
            Assert.Equal("K1OK", Assert.Single(store.Pending).Request.Qso.WorkedCallsign);
        }
        finally { Directory.Delete(directory, recursive: true); }
    }

    [Fact]
    public async Task OperatorCanSelectPendingQsoFromCurrentLogbook()
    {
        var engine = new FakeEngineClient();
        var store = new PendingQsoOperations(engine);
        engine.PendingLog = new TaskCompletionSource<LogQsoResponse>();
        engine.PendingLog.SetException(new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.Unavailable, "test")));
        await Assert.ThrowsAsync<Grpc.Core.RpcException>(() => store.SubmitAsync(new QsoRecord { WorkedCallsign = "K1OLD" }));
        engine.LogbookId = "new-logbook";
        await Assert.ThrowsAsync<Grpc.Core.RpcException>(() => store.SubmitAsync(new QsoRecord { WorkedCallsign = "K1NEW" }));
        var logger = new QsoLoggerViewModel(engine, null, store) { SelectedPendingQso = store.Pending[1] };
        engine.PendingLog = null;
        await logger.RetryPendingQsoCommand.ExecuteAsync(null);
        Assert.Equal("K1OLD", Assert.Single(store.Pending).Request.Qso.WorkedCallsign);
        Assert.Equal("K1NEW", engine.OnceRequests.Last().Qso.WorkedCallsign);
    }

    [Fact]
    public async Task MalformedEngineResponseKeepsPendingQso()
    {
        var engine = new FakeEngineClient { OnceResponseOverride = new LogQsoOnceResponse() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TEST" };
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Single(logger.PendingQsos);
        Assert.Contains("UNKNOWN", logger.LogStatusText, StringComparison.Ordinal);
        await logger.RetryPendingQsoCommand.ExecuteAsync(null);
        Assert.Single(logger.PendingQsos);
        Assert.Contains("UNKNOWN", logger.LogStatusText, StringComparison.Ordinal);
    }

    [Theory]
    [InlineData("")]
    [InlineData("not-a-uuid")]
    [InlineData("00000000-0000-0000-0000-000000000000")]
    [InlineData("9A8EC6AA-C36C-4E72-BD16-6A378508E7FA")]
    public async Task InvalidCreateResponseIdRetainsPendingOperation(string localId)
    {
        var engine = new FakeEngineClient
        {
            OnceResponseOverride = new LogQsoOnceResponse
            {
                LocalId = localId,
                Disposition = LogQsoOnceDisposition.Inserted,
                QsoState = LogQsoOnceQsoState.Active,
                QrzSyncState = LogQsoOnceSyncState.NotRequested,
                LotwSyncState = LogQsoOnceSyncState.NotRequested,
            },
        };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TEST" };
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Single(logger.PendingQsos);
        Assert.Contains("UNKNOWN", logger.LogStatusText, StringComparison.Ordinal);
    }

    [Theory]
    [InlineData(LogQsoOnceSyncState.Unspecified, LogQsoOnceSyncState.NotRequested)]
    [InlineData(LogQsoOnceSyncState.Unknown, LogQsoOnceSyncState.NotRequested)]
    [InlineData(LogQsoOnceSyncState.NotRequested, LogQsoOnceSyncState.Pending)]
    [InlineData((LogQsoOnceSyncState)99, LogQsoOnceSyncState.NotRequested)]
    public async Task InvalidSyncStatesKeepPendingOperation(LogQsoOnceSyncState qrz, LogQsoOnceSyncState lotw)
    {
        var engine = new FakeEngineClient
        {
            OnceResponseOverride = new LogQsoOnceResponse
            {
                LocalId = "9a8ec6aa-c36c-4e72-bd16-6a378508e7fa",
                Disposition = LogQsoOnceDisposition.Inserted,
                QsoState = LogQsoOnceQsoState.Active,
                QrzSyncState = qrz,
                LotwSyncState = lotw,
            },
        };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TEST" };
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Single(logger.PendingQsos);
        Assert.Contains("UNKNOWN", logger.LogStatusText, StringComparison.Ordinal);
    }

    [Fact]
    public async Task RequestedSyncAcceptsSucceededAndUnknownOutcomes()
    {
        var engine = new FakeEngineClient
        {
            OnceResponseOverride = new LogQsoOnceResponse
            {
                LocalId = "9a8ec6aa-c36c-4e72-bd16-6a378508e7fa",
                Disposition = LogQsoOnceDisposition.Replayed,
                QsoState = LogQsoOnceQsoState.Active,
                QrzSyncState = LogQsoOnceSyncState.Unknown,
                LotwSyncState = LogQsoOnceSyncState.Succeeded,
            },
        };
        var store = new PendingQsoOperations(engine);
        var operation = new PendingQsoOperation(new LogQsoOnceRequest
        {
            OperationId = Guid.NewGuid().ToString("D"),
            ExpectedLogbookId = "test-logbook",
            Qso = new QsoRecord { WorkedCallsign = "K1TEST" },
            SyncToQrz = true,
            SyncToLotw = true,
        });
        store.Pending.Add(operation);
        await store.RetryAsync(operation);
        Assert.Empty(store.Pending);
    }

    [Theory]
    [InlineData(true, false)]
    [InlineData(false, true)]
    [InlineData(true, true)]
    public async Task RequestedSyncAcceptsDefinitelyUnsentOutcome(bool qrz, bool lotw)
    {
        var response = new LogQsoOnceResponse
        {
            LocalId = "9a8ec6aa-c36c-4e72-bd16-6a378508e7fa",
            Disposition = LogQsoOnceDisposition.Inserted,
            QsoState = LogQsoOnceQsoState.Active,
            QrzSyncState = qrz ? LogQsoOnceSyncState.Failed : LogQsoOnceSyncState.NotRequested,
            LotwSyncState = lotw ? LogQsoOnceSyncState.Failed : LogQsoOnceSyncState.NotRequested,
        };
        var engine = new FakeEngineClient { OnceResponseOverride = response };
        var store = new PendingQsoOperations(engine);
        var operation = new PendingQsoOperation(new LogQsoOnceRequest
        {
            OperationId = Guid.NewGuid().ToString("D"),
            ExpectedLogbookId = "test-logbook",
            Qso = new QsoRecord { WorkedCallsign = "K1TEST" },
            SyncToQrz = qrz,
            SyncToLotw = lotw,
        });
        store.Pending.Add(operation);
        var result = await store.RetryAsync(operation);
        Assert.Empty(store.Pending);
        var notice = PendingQsoOperations.SyncNotice(result);
        Assert.Equal(qrz, notice.Contains("QRZ sync was not sent.", StringComparison.Ordinal));
        Assert.Equal(lotw, notice.Contains("LoTW sync was not sent.", StringComparison.Ordinal));
    }

    [Fact]
    public void SyncNoticeOnlyDisplaysKnownSafeDuplicateText()
    {
        const string duplicate = "QRZ reports a possible duplicate. Check the remote log before retrying.";
        var response = new LogQsoOnceResponse { QrzSyncState = LogQsoOnceSyncState.Unknown, QrzSyncError = duplicate };
        Assert.Contains(duplicate, PendingQsoOperations.SyncNotice(response), StringComparison.Ordinal);
        response.QrzSyncError = "secret provider error";
        response.LotwSyncError = "secret LoTW error";
        Assert.DoesNotContain("secret", PendingQsoOperations.SyncNotice(response), StringComparison.Ordinal);
        Assert.Contains("UNKNOWN", PendingQsoOperations.SyncNotice(response), StringComparison.Ordinal);
    }

    [Fact]
    public async Task RecoveredPendingCallsignBlocksFreshLoggerAndCardSave()
    {
        var directory = Path.Combine(Path.GetTempPath(), "qsoripper-pending-test-" + Guid.NewGuid().ToString("N"));
        CreatePrivateDirectory(directory);
        try
        {
            var id = Guid.NewGuid().ToString("D");
            var request = new LogQsoOnceRequest { OperationId = id, ExpectedLogbookId = "test-logbook", Qso = new QsoRecord { WorkedCallsign = "K1TEST" } };
            WritePrivateFile(Path.Combine(directory, id + ".pending"), Google.Protobuf.MessageExtensions.ToByteArray(request));
            var engine = new FakeEngineClient();
            var logger = new QsoLoggerViewModel(engine, null, new PendingQsoOperations(engine, directory)) { Callsign = "k1test" };
            await logger.LogQsoCommand.ExecuteAsync(null);
            Assert.Empty(engine.OnceRequests);
            Assert.Contains("pending", logger.LogStatusText, StringComparison.OrdinalIgnoreCase);

            var card = FullQsoCardViewModel.ForNew(engine, logger);
            await card.SaveCommand.ExecuteAsync(null);
            Assert.Empty(engine.OnceRequests);
            Assert.Contains("pending", card.StatusText, StringComparison.OrdinalIgnoreCase);

            logger.ClearCommand.Execute(null);
            logger.Callsign = "K2NEXT";
            await logger.LogQsoCommand.ExecuteAsync(null);
            Assert.Single(engine.OnceRequests);
            Assert.Equal("K2NEXT", engine.OnceRequests[0].Qso.WorkedCallsign);
        }
        finally { Directory.Delete(directory, recursive: true); }
    }
    private static void CreatePrivateDirectory(string path)
    {
        if (OperatingSystem.IsWindows())
        {
            Directory.CreateDirectory(path);
        }
        else
        {
            Directory.CreateDirectory(path, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        }
    }

    private static void WritePrivateFile(string path, byte[] contents)
    {
        File.WriteAllBytes(path, contents);
        if (!OperatingSystem.IsWindows())
        {
            File.SetUnixFileMode(path, UnixFileMode.UserRead | UnixFileMode.UserWrite);
        }
    }

    [Theory]
    [InlineData(LookupState.NotFound, "Not found")]
    [InlineData(LookupState.Error, "Lookup error")]
    [InlineData(LookupState.Found, "Lookup error")]
    public async Task LookupDisplaysProviderOutcome(LookupState state, string expected)
    {
        var engine = new CapturingEngineClient
        {
            LookupResponse = new LookupResponse
            {
                Result = new LookupResult
                {
                    State = state,
                    QueriedCallsign = state == LookupState.Found ? "K1OTHER" : "W1AW",
                    Record = state == LookupState.Found ? new CallsignRecord { Callsign = "K1OTHER", GridSquare = "FN31" } : null,
                },
            },
        };
        var logger = new QsoLoggerViewModel(engine);
        var completed = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
        logger.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(logger.LookupStatusText)
                && (logger.LookupStatusText is "Not found" or "Lookup error" || logger.LastLookupRecord is not null))
            {
                completed.TrySetResult(logger.LookupStatusText);
            }
        };

        logger.Callsign = "W1AW";

        Assert.Equal(expected, await completed.Task.WaitAsync(TimeSpan.FromSeconds(5)));
        Assert.Equal(string.Empty, logger.LookupGrid);
    }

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
    public async Task InvalidStructuredReportDoesNotQueueOrClearDraft()
    {
        var engine = new CapturingEngineClient();
        var logger = new QsoLoggerViewModel(engine) { Callsign = "W1AW", RstSent = "99", RstRcvd = "-10" };
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Null(engine.LastLoggedQso);
        Assert.Equal("99", logger.RstSent);
        Assert.Equal("-10", logger.RstRcvd);
        Assert.Contains("rst_sent.readability", logger.LogStatusText, StringComparison.Ordinal);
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
    public async Task SaveAllowsRetryOnlyAfterAnUnknownOutcome()
    {
        var engine = new FakeEngineClient { PendingLog = new TaskCompletionSource<LogQsoResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        var save = logger.LogQsoCommand.ExecuteAsync(null);
        var operation = Assert.Single(logger.PendingQsos);
        Assert.Contains("Saving", logger.PendingQsoText, StringComparison.OrdinalIgnoreCase);
        Assert.False(logger.RetryPendingQsoCommand.CanExecute(null));
        await logger.RetryPendingQsoCommand.ExecuteAsync(null);
        Assert.DoesNotContain("logbook", logger.LogStatusText, StringComparison.OrdinalIgnoreCase);
        Assert.Single(engine.OnceRequests);

        engine.PendingLog.SetException(new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.DeadlineExceeded, "test")));
        await save;
        Assert.Contains("UNKNOWN", logger.PendingQsoText, StringComparison.Ordinal);
        Assert.True(logger.RetryPendingQsoCommand.CanExecute(null));

        engine.PendingLog = new TaskCompletionSource<LogQsoResponse>();
        var retry = logger.RetryPendingQsoCommand.ExecuteAsync(null);
        Assert.Contains("Saving", logger.PendingQsoText, StringComparison.OrdinalIgnoreCase);
        await Assert.ThrowsAsync<InvalidOperationException>(() => logger.PendingOperations.RetryAsync(operation));
        engine.PendingLog.SetResult(new LogQsoResponse());
        await retry;
        Assert.Equal(2, engine.OnceRequests.Count);
        Assert.Equal(engine.OnceRequests[0], engine.OnceRequests[1]);
        Assert.Empty(logger.PendingQsos);
        Assert.Empty(logger.PendingQsoText);
        Assert.False(logger.RetryPendingQsoCommand.CanExecute(null));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task LoggerAndCardCannotBothSubmitWhileCheckingIdentity(bool cardFirst)
    {
        var engine = new FakeEngineClient { PendingIdentity = new TaskCompletionSource<GetLogbookIdentityResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        var card = FullQsoCardViewModel.ForNew(engine, logger);
        var first = cardFirst ? card.SaveCommand : logger.LogQsoCommand;
        var second = cardFirst ? logger.LogQsoCommand : card.SaveCommand;

        var save = first.ExecuteAsync(null);
        var duplicate = second.ExecuteAsync(null);
        engine.PendingIdentity.SetResult(new GetLogbookIdentityResponse { LogbookId = engine.LogbookId });
        await Task.WhenAll(save, duplicate);
        Assert.Equal("K1FIRST", Assert.Single(engine.OnceRequests).Qso.WorkedCallsign);
        Assert.Empty(logger.PendingQsos);
    }

    [Fact]
    public async Task PreparingOneCallsignLeavesOtherPendingRequestsAvailable()
    {
        var engine = new FakeEngineClient { PendingLog = new TaskCompletionSource<LogQsoResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        var first = logger.LogQsoCommand.ExecuteAsync(null);
        engine.PendingLog.SetException(new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.Unavailable, "test")));
        await first;
        var unknown = Assert.Single(logger.PendingQsos);

        logger.Callsign = "K2NEXT";
        engine.PendingLog = new TaskCompletionSource<LogQsoResponse>();
        var second = logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Equal(2, logger.PendingQsos.Count);
        Assert.Same(unknown, logger.SelectedPendingQso);
        Assert.True(logger.RetryPendingQsoCommand.CanExecute(null));
        Assert.Contains("UNKNOWN", logger.PendingQsoText, StringComparison.Ordinal);
        logger.SelectedPendingQso = logger.PendingQsos[1];
        Assert.False(logger.RetryPendingQsoCommand.CanExecute(null));
        Assert.Contains("Saving", logger.PendingQsoText, StringComparison.Ordinal);
        engine.PendingLog.SetResult(new LogQsoResponse());
        await second;
        Assert.Same(unknown, logger.SelectedPendingQso);
        Assert.True(logger.RetryPendingQsoCommand.CanExecute(null));
    }

    [Fact]
    public async Task FailedIdentityCheckReleasesCallsignAndDoesNotSendQso()
    {
        var engine = new FakeEngineClient { PendingIdentity = new TaskCompletionSource<GetLogbookIdentityResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        var save = logger.LogQsoCommand.ExecuteAsync(null);
        await Assert.ThrowsAsync<InvalidOperationException>(() => logger.PendingOperations.SubmitAsync(
            new QsoRecord { WorkedCallsign = " k1first " }));
        engine.PendingIdentity.SetException(new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.Unavailable, "test")));
        await save;
        Assert.Empty(engine.OnceRequests);
        Assert.Equal("K1FIRST", logger.Callsign);
        Assert.Contains("No QSO was sent", logger.LogStatusText, StringComparison.Ordinal);
        engine.PendingIdentity = null;
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Single(engine.OnceRequests);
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
        logger.NotifyRstSentManuallySet();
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
            logger.NotifyRstSentManuallySet();
        }

        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            Band = Band._40M,
            Mode = Mode.Cw,
            FrequencyHz = 7_025_000,
        });

        Assert.Equal(expected, logger.RstSent);
        Assert.Equal("599", logger.RstRcvd);
    }

    [Theory]
    [InlineData("")]
    [InlineData("59")]
    [InlineData("57")]
    public async Task ReceivedReportEditsBeforeCallsignLeaveSentReportAutomatic(string report)
    {
        var engine = new CapturingEngineClient();
        var logger = new QsoLoggerViewModel(engine) { RstRcvd = report };
        logger.NotifyRstReceivedManuallySet();
        logger.Callsign = "K1TST";
        logger.SelectedModeIndex = OperatorOptions.FindModeIndex(Mode.Cw, null);
        await logger.LogQsoCommand.ExecuteAsync(null);
        Assert.Equal(report, engine.LastLoggedQso!.RstReceived.Raw);
        Assert.Equal("599", engine.LastLoggedQso.RstSent.Raw);
        Assert.Equal("599", logger.RstRcvd);
        logger.SelectedModeIndex = OperatorOptions.FindModeIndex(Mode.Ssb, null);
        Assert.Equal("59", logger.RstRcvd);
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

    internal sealed class FakeEngineClient : IEngineClient
    {
        public QsoRecord? LastLoggedQso { get; private set; }
        public TaskCompletionSource<LogQsoResponse>? PendingLog { get; set; }
        public TaskCompletionSource<GetLogbookIdentityResponse>? PendingIdentity { get; set; }
        public string LogbookId { get; set; } = "test-logbook";
        public List<LogQsoOnceRequest> OnceRequests { get; } = [];
        public LogQsoOnceResponse? OnceResponseOverride { get; set; }
        public ListUnresolvedUploadsResponse Uploads { get; set; } = new();
        public Grpc.Core.RpcException? UploadListError { get; set; }
        public Grpc.Core.RpcException? UploadResolveError { get; set; }
        public ListUnresolvedUploadsRequest? LastUploadListRequest { get; private set; }
        public List<ResolveUnresolvedUploadRequest> UploadResolveRequests { get; } = [];

        public Task<ListUnresolvedUploadsResponse> ListUnresolvedUploadsAsync(ListUnresolvedUploadsRequest request, CancellationToken ct = default)
        {
            LastUploadListRequest = request.Clone();
            return UploadListError is null ? Task.FromResult(Uploads.Clone()) : Task.FromException<ListUnresolvedUploadsResponse>(UploadListError);
        }

        public Task<ResolveUnresolvedUploadResponse> ResolveUnresolvedUploadAsync(ResolveUnresolvedUploadRequest request, CancellationToken ct = default)
        {
            UploadResolveRequests.Add(request.Clone());
            return UploadResolveError is null ? Task.FromResult(new ResolveUnresolvedUploadResponse()) : Task.FromException<ResolveUnresolvedUploadResponse>(UploadResolveError);
        }

        public Task<GetLogbookIdentityResponse> GetLogbookIdentityAsync(CancellationToken ct = default) =>
            PendingIdentity?.Task ?? Task.FromResult(new GetLogbookIdentityResponse { LogbookId = LogbookId });

        public async Task<LogQsoOnceResponse> LogQsoOnceAsync(LogQsoOnceRequest request, CancellationToken ct = default)
        {
            OnceRequests.Add(request.Clone());
            if (OnceResponseOverride is { } response)
            {
                return response.Clone();
            }
            await LogQsoAsync(request.Qso, request.SyncToQrz, ct);
            return new LogQsoOnceResponse { LocalId = "9a8ec6aa-c36c-4e72-bd16-6a378508e7fa", Disposition = LogQsoOnceDisposition.Inserted, QsoState = LogQsoOnceQsoState.Active, QrzSyncState = LogQsoOnceSyncState.NotRequested, LotwSyncState = LogQsoOnceSyncState.NotRequested };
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
        public LookupResponse? LookupResponse { get; set; }

        public Task<GetLogbookIdentityResponse> GetLogbookIdentityAsync(CancellationToken ct = default) =>
            Task.FromResult(new GetLogbookIdentityResponse { LogbookId = "test-logbook" });

        public async Task<LogQsoOnceResponse> LogQsoOnceAsync(LogQsoOnceRequest request, CancellationToken ct = default)
        {
            await LogQsoAsync(request.Qso, request.SyncToQrz, ct);
            return new LogQsoOnceResponse { LocalId = "9a8ec6aa-c36c-4e72-bd16-6a378508e7fa", Disposition = LogQsoOnceDisposition.Inserted, QsoState = LogQsoOnceQsoState.Active, QrzSyncState = LogQsoOnceSyncState.NotRequested, LotwSyncState = LogQsoOnceSyncState.NotRequested };
        }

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
            LookupResponse is { } response ? Task.FromResult(response) : throw new NotImplementedException();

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
