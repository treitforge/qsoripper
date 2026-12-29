using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Services;
using Xunit.Sdk;

namespace QsoRipper.Gui.Tests;

public sealed class FullQsoCardViewModelTests
{
    private const string FirstLoggedId = "9a8ec6aa-c36c-4e72-bd16-6a378508e7fa";
    private const string DefaultLoggedId = "75165594-8624-4b87-bc0d-e7f679b870d4";

    [Fact]
    public void ImportedGridIndicatorTracksTheOriginalGrid()
    {
        var source = new QsoRecord { WorkedCallsign = "W1AW/8", WorkedGrid = "FN31", WorkedGridUnverified = true };
        var card = FullQsoCardViewModel.ForEdit(new RecordingEngineClient(), source);
        Assert.True(card.IsWorkedGridUnverified);
        card.WorkedGrid = "EN80";
        Assert.False(card.IsWorkedGridUnverified);
        card.WorkedGrid = "FN31";
        Assert.True(card.IsWorkedGridUnverified);
    }

    [Fact]
    public async Task RejectedCardDraftSurvivesCloseAndIsRetiredOnlyAfterReplacementIsStaged()
    {
        var directory = Path.Combine(Path.GetTempPath(), "qsoripper-rejected-card-test-" + Guid.NewGuid().ToString("N"));
        try
        {
            var engine = new RecordingEngineClient { LogResponseOverride = new LogQsoOnceResponse { Disposition = LogQsoOnceDisposition.Rejected } };
            var store = new PendingQsoOperations(engine, directory);
            var logger = new QsoLoggerViewModel(engine, null, store) { Callsign = "K1TEST" };
            var card = FullQsoCardViewModel.ForNew(engine, logger);
            card.Comment = "original";
            await card.SaveCommand.ExecuteAsync(null);
            card.CloseCommand.Execute(null);

            var recovered = new PendingQsoOperations(engine, directory);
            var rejected = Assert.Single(recovered.Pending);
            Assert.True(rejected.IsRejected);
            Assert.Equal("original", rejected.Request.Qso.Comment);

            var restored = FullQsoCardViewModel.ForRestoredNew(engine, new QsoLoggerViewModel(engine, null, recovered), rejected);
            restored.Comment = "corrected";
            engine.LogResponseOverride = null;
            engine.LogException = new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.Unavailable, "test"));
            await restored.SaveCommand.ExecuteAsync(null);

            var pending = Assert.Single(new PendingQsoOperations(engine, directory).Pending);
            Assert.False(pending.IsRejected);
            Assert.Equal("corrected", pending.Request.Qso.Comment);
            Assert.NotEqual(rejected.Request.OperationId, pending.Request.OperationId);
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
    public async Task RejectedRetryKeepsCardOpenAndAllowsCorrection()
    {
        var engine = new RecordingEngineClient
        {
            LogException = new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.Unavailable, "test")),
        };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TEST" };
        var card = FullQsoCardViewModel.ForNew(engine, logger);
        await card.SaveCommand.ExecuteAsync(null);
        Assert.Single(logger.PendingQsos);
        card.Comment = "corrected";
        engine.LogException = null;
        engine.LogResponseOverride = new LogQsoOnceResponse { Disposition = LogQsoOnceDisposition.Rejected };
        await card.RetryPendingCreateCommand.ExecuteAsync(null);
        Assert.True(Assert.Single(logger.PendingQsos).IsRejected);
        Assert.False(card.IsEditingExisting);
        Assert.Equal("corrected", card.Comment);
        Assert.Contains("validation", card.StatusText, StringComparison.OrdinalIgnoreCase);

        engine.LogResponseOverride = null;
        await card.SaveCommand.ExecuteAsync(null);
        Assert.Equal(3, engine.LogCalls);
        Assert.Equal("corrected", engine.LastLogRequest!.Qso.Comment);
    }
    [Theory]
    [InlineData("")]
    [InlineData("different-qso")]
    public async Task InvalidResolvedRecordIdentityKeepsCardDraft(string returnedId)
    {
        var original = new QsoRecord
        {
            LocalId = "qso-1",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Band = Band._20M,
            Mode = Mode.Cw,
            Comment = "original",
        };
        var current = original.Clone();
        current.Comment = "remote";
        var group = new QsoMergeConflictGroup { FieldPaths = { "comment" } };
        var returned = original.Clone();
        returned.LocalId = returnedId;
        var engine = new RecordingEngineClient
        {
            Conflict = new QsoMergeConflict { CurrentQso = current, Groups = { group } },
            ResolveResponse = new MergeQsoUpdateResponse { Qso = returned },
        };
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        card.Comment = "my edit";
        card.ConflictPresenter = (_, _, _) => Task.FromResult<QsoConflictResolutionResult?>(
            new QsoConflictResolutionResult(current.Clone(),
                [new QsoMergeResolution { Group = group.Clone(), Choice = QsoMergeChoice.Draft }]));
        var closed = false;
        card.CloseRequested += (_, _) => closed = true;

        await card.SaveCommand.ExecuteAsync(null);

        Assert.False(closed);
        Assert.Equal("my edit", card.Comment);
        Assert.Equal("qso-1", card.LocalId);
        Assert.Null(card.LastCommittedQso);
        Assert.NotEmpty(card.StatusText);
    }
    [Fact]
    public async Task ExistingCardSendsOriginalQsoToProtectedUpdate()
    {
        var engine = new RecordingEngineClient();
        var original = new QsoRecord
        {
            LocalId = "qso-1",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            Band = Band._20M,
            Mode = Mode.Cw,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Comment = "original",
        };
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        card.Comment = "my edit";

        await card.SaveCommand.ExecuteAsync(null);

        Assert.Equal(original, engine.LastMergeBase);
        Assert.Equal("my edit", engine.LastUpdatedQso?.Comment);
    }

    [Theory]
    [InlineData(Grpc.Core.StatusCode.Aborted, "conflict")]
    [InlineData(Grpc.Core.StatusCode.Unimplemented, "does not support")]
    [InlineData(Grpc.Core.StatusCode.DeadlineExceeded, "UNKNOWN")]
    [InlineData(Grpc.Core.StatusCode.Unavailable, "UNKNOWN")]
    public async Task ProtectedUpdateFailureKeepsCardAndDraft(Grpc.Core.StatusCode status, string message)
    {
        var engine = new RecordingEngineClient { MergeException = new Grpc.Core.RpcException(new Grpc.Core.Status(status, "failure")) };
        var original = new QsoRecord
        {
            LocalId = "qso-1",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            Band = Band._20M,
            Mode = Mode.Cw,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
        };
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        var closed = false;
        card.CloseRequested += (_, _) => closed = true;
        card.Comment = "keep this draft";

        await card.SaveCommand.ExecuteAsync(null);

        Assert.False(closed);
        Assert.Equal("keep this draft", card.Comment);
        Assert.Contains(message, card.StatusText, StringComparison.OrdinalIgnoreCase);
        Assert.Equal(0, engine.LegacyUpdateCalls);
    }

    [Fact]
    public async Task ConflictChoiceRetriesAgainstExactlyThePresentedSnapshot()
    {
        var original = new QsoRecord
        {
            LocalId = "qso-1",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            Band = Band._20M,
            Mode = Mode.Cw,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Comment = "old",
        };
        var current = original.Clone();
        current.Comment = "remote";
        var group = new QsoMergeConflictGroup { FieldPaths = { "comment" } };
        var conflict = new QsoMergeConflict { CurrentQso = current, Groups = { group } };
        var engine = new RecordingEngineClient { Conflict = conflict };
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        card.Comment = "local";
        card.ConflictPresenter = (seenBase, seenDraft, seenConflict) =>
        {
            Assert.Equal(original, seenBase);
            Assert.Equal("local", seenDraft.Comment);
            Assert.Equal(current, seenConflict.CurrentQso);
            return Task.FromResult<QsoConflictResolutionResult?>(new QsoConflictResolutionResult(
                current.Clone(), [new QsoMergeResolution { Group = group.Clone(), Choice = QsoMergeChoice.Draft }]));
        };

        await card.SaveCommand.ExecuteAsync(null);

        Assert.Equal(original, engine.LastResolveBase);
        Assert.Equal("local", engine.LastResolveDraft?.Comment);
        Assert.Equal(current, engine.LastResolveCurrent);
        Assert.Equal(QsoMergeChoice.Draft, Assert.Single(engine.LastResolutions).Choice);
        Assert.Equal(0, engine.LegacyUpdateCalls);
    }

    [Fact]
    public async Task StaleConflictChoiceDoesNotRetryOrDiscardDraft()
    {
        var original = new QsoRecord
        {
            LocalId = "qso-1",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            Band = Band._20M,
            Mode = Mode.Cw,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
        };
        var current = original.Clone();
        current.Comment = "remote";
        var group = new QsoMergeConflictGroup { FieldPaths = { "comment" } };
        var conflict = new QsoMergeConflict { CurrentQso = current, Groups = { group } };
        var engine = new RecordingEngineClient
        {
            Conflict = conflict,
            ResolveResponse = new MergeQsoUpdateResponse { Conflict = new QsoMergeConflict { CurrentQso = current.Clone() } },
        };
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        var presentations = 0;
        card.Comment = "local";
        card.ConflictPresenter = (_, _, _) =>
        {
            presentations++;
            return Task.FromResult<QsoConflictResolutionResult?>(new QsoConflictResolutionResult(
                current.Clone(), [new QsoMergeResolution { Group = group.Clone(), Choice = QsoMergeChoice.Current }]));
        };

        await card.SaveCommand.ExecuteAsync(null);

        Assert.Equal(1, presentations);
        Assert.Equal(1, engine.ResolveCalls);
        Assert.Equal("local", card.Comment);
        Assert.Contains("changed while resolving", card.StatusText, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public async Task CancelingConflictPreservesDraftWithoutRetry()
    {
        var original = new QsoRecord
        {
            LocalId = "qso-1",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            Band = Band._20M,
            Mode = Mode.Cw,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
        };
        var group = new QsoMergeConflictGroup { FieldPaths = { "comment" } };
        var engine = new RecordingEngineClient { Conflict = new QsoMergeConflict { CurrentQso = original.Clone(), Groups = { group } } };
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        var closed = false;
        card.CloseRequested += (_, _) => closed = true;
        card.Comment = "my draft";
        card.ConflictPresenter = (_, _, _) => Task.FromResult<QsoConflictResolutionResult?>(null);

        await card.SaveCommand.ExecuteAsync(null);

        Assert.False(closed);
        Assert.Equal("my draft", card.Comment);
        Assert.Equal(0, engine.ResolveCalls);
        Assert.Contains("conflict", card.StatusText, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public async Task LaterFullCardEditsRemainOpenAndRebaseAfterSave()
    {
        var engine = new RecordingEngineClient { PendingMerge = new TaskCompletionSource<MergeQsoUpdateResponse>() };
        var original = new QsoRecord
        {
            LocalId = "qso-1",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            Band = Band._20M,
            Mode = Mode.Cw,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Comment = "original",
        };
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        var closed = false;
        card.CloseRequested += (_, _) => closed = true;
        card.Comment = "first edit";
        var pending = card.SaveCommand.ExecuteAsync(null);
        var submitted = engine.LastUpdatedQso!.Clone();
        card.Comment = "original";
        card.WorkedCallsign = "K1COR";
        var stored = submitted.Clone();
        stored.WorkedGrid = "FN31";
        engine.PendingMerge.SetResult(new MergeQsoUpdateResponse { Qso = stored });

        await pending;

        Assert.False(closed);
        Assert.Equal("original", card.Comment);
        Assert.True(card.IsEditingExisting);
        Assert.Equal(original.LocalId, card.LocalId);
        Assert.Equal("FN31", card.LastCommittedQso?.WorkedGrid);
        engine.PendingMerge = null;
        await card.SaveCommand.ExecuteAsync(null);
        Assert.Equal("first edit", engine.LastMergeBase?.Comment);
        Assert.False(engine.LastMergeBase?.HasWorkedGrid);
        Assert.Equal("original", engine.LastUpdatedQso?.Comment);
        Assert.Equal("K1COR", engine.LastUpdatedQso?.WorkedCallsign);
        Assert.Equal(original.LocalId, engine.LastUpdatedQso?.LocalId);
        Assert.Equal(0, engine.LogCalls);
        Assert.False(engine.LastUpdatedQso?.HasWorkedGrid);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task LaterCallsignCreatesANewContactAfterSaveOrRetry(bool timeout)
    {
        var engine = new RecordingEngineClient { PendingLog = new TaskCompletionSource<LogQsoOnceResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        var card = FullQsoCardViewModel.ForNew(engine, logger);
        var closed = false;
        card.CloseRequested += (_, _) => closed = true;
        var pending = card.SaveCommand.ExecuteAsync(null);
        card.WorkedCallsign = "K2NEXT";
        card.Comment = "new draft";
        var firstRequest = engine.LastLogRequest!;
        if (timeout)
        {
            engine.PendingLog.SetException(new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.DeadlineExceeded, "timeout")));
            await pending;
            Assert.True(card.HasPendingCreate);
            engine.PendingLog = null;
            await card.RetryPendingCreateCommand.ExecuteAsync(null);
            Assert.Equal(firstRequest, engine.LastLogRequest);
        }
        else
        {
            engine.PendingLog.SetResult(new LogQsoOnceResponse
            {
                LocalId = FirstLoggedId,
                Disposition = LogQsoOnceDisposition.Inserted,
                QsoState = LogQsoOnceQsoState.Active,
                QrzSyncState = LogQsoOnceSyncState.NotRequested,
                LotwSyncState = LogQsoOnceSyncState.NotRequested,
            });
            await pending;
        }

        Assert.False(closed);
        Assert.Equal("K2NEXT", card.WorkedCallsign);
        Assert.Equal("new draft", card.Comment);
        Assert.False(card.IsEditingExisting);
        Assert.True(string.IsNullOrEmpty(card.LocalId));
        Assert.Empty(logger.Callsign);
        Assert.DoesNotContain("F10", card.CardSubtitle, StringComparison.Ordinal);
        Assert.Contains("new QSO", card.StatusText, StringComparison.Ordinal);
        engine.PendingLog = null;
        await card.SaveCommand.ExecuteAsync(null);
        Assert.Equal(timeout ? 3 : 2, engine.LogCalls);
        Assert.NotEqual(firstRequest.OperationId, engine.LastLogRequest!.OperationId);
        Assert.Equal("K1FIRST", firstRequest.Qso.WorkedCallsign);
        Assert.Equal("K2NEXT", engine.LastLogRequest.Qso.WorkedCallsign);
        Assert.Equal("new draft", engine.LastLogRequest.Qso.Comment);
        Assert.Null(engine.LastUpdatedQso);
        Assert.True(closed);
    }

    [Fact]
    public async Task UnknownCreateRetriesFrozenOperationAndPreservesLaterEdits()
    {
        var engine = new RecordingEngineClient
        {
            LogException = new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.DeadlineExceeded, "timeout")),
        };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        var card = FullQsoCardViewModel.ForNew(engine, logger);

        await card.SaveCommand.ExecuteAsync(null);
        Assert.Contains("UNKNOWN", card.StatusText, StringComparison.Ordinal);
        var operation = Assert.Single(logger.PendingOperations.Pending);
        var request = engine.LastLogRequest!.Clone();
        card.Comment = "later edit";
        await card.SaveCommand.ExecuteAsync(null);
        Assert.Equal(1, engine.LogCalls);

        engine.LogException = null;
        await logger.PendingOperations.RetryAsync(operation);

        Assert.Equal(request, engine.LastLogRequest);
        Assert.True(card.IsEditingExisting);
        Assert.Equal("later edit", card.Comment);
        Assert.Empty(logger.PendingOperations.Pending);
        Assert.Empty(logger.Callsign);
        await card.SaveCommand.ExecuteAsync(null);
        Assert.Equal("K1FIRST", engine.LastMergeBase?.WorkedCallsign);
        Assert.Equal("later edit", engine.LastUpdatedQso?.Comment);
    }

    [Fact]
    public async Task RetryFromLoggerClearsUnchangedDraftAfterCardCloses()
    {
        var engine = new RecordingEngineClient
        {
            LogException = new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.DeadlineExceeded, "timeout")),
        };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        using (var card = FullQsoCardViewModel.ForNew(engine, logger))
        {
            await card.SaveCommand.ExecuteAsync(null);
            Assert.True(card.HasPendingCreate);
        }

        var request = engine.LastLogRequest!.Clone();
        engine.LogException = null;
        await logger.RetryPendingQsoCommand.ExecuteAsync(null);

        Assert.Equal(request, engine.LastLogRequest);
        Assert.Empty(logger.PendingQsos);
        Assert.Empty(logger.Callsign);
        Assert.Contains("K1FIRST", logger.LogStatusText, StringComparison.Ordinal);
    }

    [Theory]
    [InlineData(false, false)]
    [InlineData(false, true)]
    [InlineData(true, false)]
    [InlineData(true, true)]
    public async Task CardSaveIgnoresRigPollsButKeepsOperatorInput(bool closeCard, bool editReport)
    {
        var engine = new RecordingEngineClient
        {
            LogException = new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.DeadlineExceeded, "timeout")),
        };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        var card = FullQsoCardViewModel.ForNew(engine, logger);
        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            Band = Band._40M,
            Mode = Mode.Cw,
            FrequencyHz = 7_025_123,
        });
        await card.SaveCommand.ExecuteAsync(null);
        Assert.True(card.HasPendingCreate);
        if (closeCard)
        {
            card.Dispose();
        }
        if (editReport)
        {
            logger.NotifyRstReceivedManuallySet();
            logger.RstRcvd = "579";
        }
        logger.ApplyRigSnapshot(new RigSnapshot
        {
            Status = RigConnectionStatus.Connected,
            Band = Band._20M,
            Mode = Mode.Ssb,
            FrequencyHz = 14_210_123,
        });
        engine.LogException = null;
        await logger.RetryPendingQsoCommand.ExecuteAsync(null);

        Assert.Equal(editReport ? "K1FIRST" : string.Empty, logger.Callsign);
        Assert.Equal(editReport ? "579" : "59", logger.RstRcvd);
        Assert.Equal("14.210.123", logger.FrequencyMhz);
        Assert.Equal(14_225_000ul, engine.LastLogRequest!.Qso.FrequencyHz);
        Assert.Empty(logger.PendingQsos);
    }

    [Fact]
    public async Task PendingCardBlocksReopenedCardAndRetriesWithoutLosingEdits()
    {
        var engine = new RecordingEngineClient
        {
            LogException = new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.Unavailable, "test")),
        };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        var card = FullQsoCardViewModel.ForNew(engine, logger);
        await card.SaveCommand.ExecuteAsync(null);
        var reopened = FullQsoCardViewModel.ForNew(engine, logger);
        await reopened.SaveCommand.ExecuteAsync(null);
        Assert.Equal(1, engine.LogCalls);
        Assert.Contains("pending", reopened.StatusText, StringComparison.OrdinalIgnoreCase);

        card.Comment = "newer edit";
        engine.LogException = null;
        await card.RetryPendingCreateCommand.ExecuteAsync(null);
        Assert.Equal(2, engine.LogCalls);
        Assert.True(card.IsEditingExisting);
        Assert.Equal("newer edit", card.Comment);
        Assert.Empty(logger.PendingQsos);
    }

    [Theory]
    [InlineData(LogQsoOnceQsoState.Deleted)]
    [InlineData(LogQsoOnceQsoState.Purged)]
    public async Task InactiveReplayDoesNotBlockTheNextContact(LogQsoOnceQsoState state)
    {
        var engine = new RecordingEngineClient { PendingLog = new TaskCompletionSource<LogQsoOnceResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        using var card = FullQsoCardViewModel.ForNew(engine, logger);
        var pending = card.SaveCommand.ExecuteAsync(null);
        var first = engine.LastLogRequest!;
        card.WorkedCallsign = "K2NEXT";
        card.Comment = "next contact";
        engine.PendingLog.SetException(new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.DeadlineExceeded, "timeout")));
        await pending;
        engine.PendingLog = null;
        engine.LogResponseOverride = new LogQsoOnceResponse
        {
            LocalId = FirstLoggedId,
            Disposition = LogQsoOnceDisposition.Replayed,
            QsoState = state,
            QrzSyncState = LogQsoOnceSyncState.NotRequested,
            LotwSyncState = LogQsoOnceSyncState.NotRequested,
        };
        await card.RetryPendingCreateCommand.ExecuteAsync(null);
        Assert.Equal(first, engine.LastLogRequest);
        Assert.False(card.IsEditingExisting);
        Assert.Equal("K2NEXT", card.WorkedCallsign);
        Assert.Equal("next contact", card.Comment);
        var status = card.StatusText;

        engine.LogResponseOverride = null;
        await card.SaveCommand.ExecuteAsync(null);

        Assert.Equal(3, engine.LogCalls);
        Assert.NotEqual(first.OperationId, engine.LastLogRequest!.OperationId);
        Assert.Equal("K2NEXT", engine.LastLogRequest.Qso.WorkedCallsign);
        Assert.Null(engine.LastUpdatedQso);
        Assert.Contains("K1FIRST", status, StringComparison.Ordinal);
        Assert.Contains("new QSO", status, StringComparison.Ordinal);
    }

    [Theory]
    [InlineData(LogQsoOnceQsoState.Deleted)]
    [InlineData(LogQsoOnceQsoState.Purged)]
    public async Task NonActiveCreateCannotBeSubmittedAgain(LogQsoOnceQsoState state)
    {
        var engine = new RecordingEngineClient { CreateState = state };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        var card = FullQsoCardViewModel.ForNew(engine, logger);

        await card.SaveCommand.ExecuteAsync(null);
        await card.SaveCommand.ExecuteAsync(null);

        Assert.Equal(1, engine.LogCalls);
        Assert.False(card.IsEditingExisting);
        Assert.Equal("K1FIRST", logger.Callsign);
    }

    [Fact]
    public async Task SavingCardDoesNotClearNewerLoggerDraft()
    {
        var engine = new RecordingEngineClient { PendingLog = new TaskCompletionSource<LogQsoOnceResponse>() };
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1FIRST" };
        var card = FullQsoCardViewModel.ForNew(engine, logger);
        var pending = card.SaveCommand.ExecuteAsync(null);
        logger.Callsign = "K2NEXT";
        engine.PendingLog.SetResult(new LogQsoOnceResponse { LocalId = FirstLoggedId, Disposition = LogQsoOnceDisposition.Inserted, QsoState = LogQsoOnceQsoState.Active, QrzSyncState = LogQsoOnceSyncState.NotRequested, LotwSyncState = LogQsoOnceSyncState.NotRequested });

        await pending;

        Assert.Equal("K2NEXT", logger.Callsign);
    }

    [Fact]
    public async Task LookupUsesTheRequestedAliasAndRejectsUnrelatedData()
    {
        var engine = new RecordingEngineClient();
        var lookup = LookupWithGrid("NEW1CALL", "FN31");
        lookup.Result.QueriedCallsign = "OTHER";
        engine.LookupResponsesByCallsign["W1AW"] = lookup;
        var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine) { Callsign = "W1AW" });
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        Assert.Equal("Lookup error", card.LookupStatusText);
        Assert.Empty(card.WorkedGrid);
        lookup.Result.QueriedCallsign = " w1aw ";
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        Assert.Equal("FN31", card.WorkedGrid);
    }

    [Fact]
    public async Task DisabledQrzIsSeparateFromWorkedSite()
    {
        var engine = new RecordingEngineClient();
        engine.LookupResponsesByCallsign["IW9FFI"] = new LookupResponse
        {
            Result = new LookupResult { State = LookupState.Error, ErrorMessage = "QRZ XML lookup is disabled (no credentials configured)." },
        };
        var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine) { Callsign = "IW9FFI" });
        card.WorkedSites = "IT-1128";
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        Assert.Equal("QRZ callsign lookup is disabled.", card.LookupStatusText);
        Assert.Equal("IT-1128", card.WorkedSites);
    }

    [Fact]
    public async Task LookupFailureDoesNotExposeProviderDetails()
    {
        var engine = new RecordingEngineClient();
        engine.LookupResponsesByCallsign["W1AW"] = new LookupResponse
        {
            Result = new LookupResult { State = LookupState.Error, ErrorMessage = "sensitive provider detail" },
        };
        var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine) { Callsign = "W1AW" });

        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);

        Assert.Equal("Lookup error", card.LookupStatusText);
    }

    [Fact]
    public async Task EditingOneExtraFieldPreservesOtherMultilineValues()
    {
        var engine = new RecordingEngineClient();
        var original = new QsoRecord
        {
            LocalId = "multiline",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            Band = Band._20M,
            Mode = Mode.Ssb,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
        };
        original.ExtraFields["APP_A"] = "  café\r\nOTHER=value  ";
        original.ExtraFields["APP_B"] = "before";
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        card.ExtraFields.Single(field => field.Key == "APP_B").Value = "after";

        await card.SaveCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastUpdatedQso);
        Assert.Equal("  café\r\nOTHER=value  ", engine.LastUpdatedQso.ExtraFields["APP_A"]);
        Assert.Equal("after", engine.LastUpdatedQso.ExtraFields["APP_B"]);
        Assert.Equal(2, engine.LastUpdatedQso.ExtraFields.Count);
    }

    [Theory]
    [InlineData("")]
    [InlineData("INVALID KEY")]
    [InlineData("BAD=KEY")]
    [InlineData("BAD\nKEY")]
    public async Task EditingAnotherFieldPreservesArbitraryKeys(string key)
    {
        var engine = new RecordingEngineClient();
        var original = new QsoRecord
        {
            LocalId = "invalid-key",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            Band = Band._20M,
            Mode = Mode.Ssb,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
        };
        original.ExtraFields[key] = "keep\nthis";
        original.ExtraFields["OTHER"] = "before";
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        card.ExtraFields.Single(field => field.Key == "OTHER").Value = "after";

        await card.SaveCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastUpdatedQso);
        Assert.Equal("keep\nthis", engine.LastUpdatedQso.ExtraFields[key]);
        Assert.Equal("after", engine.LastUpdatedQso.ExtraFields["OTHER"]);
    }

    [Fact]
    public async Task DuplicateExtraFieldKeysAreRejectedWithoutLosingDraft()
    {
        var engine = new RecordingEngineClient();
        var original = new QsoRecord
        {
            LocalId = "duplicate-key",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            Band = Band._20M,
            Mode = Mode.Ssb,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
        };
        original.ExtraFields["APP_A"] = "one";
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        card.AddExtraFieldCommand.Execute(null);
        card.ExtraFields[1].Key = "APP_A";
        card.ExtraFields[1].Value = "two";

        await card.SaveCommand.ExecuteAsync(null);

        Assert.Null(engine.LastUpdatedQso);
        Assert.Contains("duplicated", card.StatusText, StringComparison.OrdinalIgnoreCase);
        Assert.Equal(2, card.ExtraFields.Count);
    }

    [Fact]
    public async Task ExtraFieldKeysAreCaseSensitive()
    {
        var engine = new RecordingEngineClient();
        var original = new QsoRecord
        {
            LocalId = "case-sensitive-keys",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            Band = Band._20M,
            Mode = Mode.Ssb,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
        };
        original.ExtraFields["APP_A"] = "one";
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        card.AddExtraFieldCommand.Execute(null);
        card.ExtraFields[1].Key = "app_a";
        card.ExtraFields[1].Value = "two";

        await card.SaveCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastUpdatedQso);
        Assert.Equal("one", engine.LastUpdatedQso.ExtraFields["APP_A"]);
        Assert.Equal("two", engine.LastUpdatedQso.ExtraFields["app_a"]);
    }

    [Fact]
    public async Task ReplacingOneKeyWithDuplicateCannotDiscardTheEdit()
    {
        var engine = new RecordingEngineClient();
        var original = new QsoRecord
        {
            LocalId = "duplicate-existing",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            Band = Band._20M,
            Mode = Mode.Ssb,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
        };
        original.ExtraFields["APP_A"] = "same";
        original.ExtraFields["APP_B"] = "same";
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        card.ExtraFields[1].Key = "APP_A";

        await card.SaveCommand.ExecuteAsync(null);

        Assert.Null(engine.LastUpdatedQso);
        Assert.Contains("duplicated", card.StatusText, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public async Task RemovingExtraFieldDoesNotChangeOtherValues()
    {
        var engine = new RecordingEngineClient();
        var original = new QsoRecord
        {
            LocalId = "remove-extra",
            WorkedCallsign = "K1TEST",
            StationCallsign = "N0CALL",
            Band = Band._20M,
            Mode = Mode.Ssb,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
        };
        original.ExtraFields["APP_A"] = "  keep\r\nline=2  ";
        original.ExtraFields["APP_B"] = "remove";
        var card = FullQsoCardViewModel.ForEdit(engine, original);
        card.ExtraFields.Single(field => field.Key == "APP_B").RemoveCommand.Execute(null);

        await card.SaveCommand.ExecuteAsync(null);

        Assert.NotNull(engine.LastUpdatedQso);
        Assert.Single(engine.LastUpdatedQso.ExtraFields);
        Assert.Equal("  keep\r\nline=2  ", engine.LastUpdatedQso.ExtraFields["APP_A"]);
    }

    [Fact]
    public async Task CorrectedCallsignAutomaticallyRefreshesSavedLookupDetails()
    {
        var engine = new RecordingEngineClient();
        engine.LookupResponsesByCallsign["NU4E"] = LookupWithGrid("NU4E", "EM74");
        using var card = FullQsoCardViewModel.ForEdit(engine, new QsoRecord
        {
            LocalId = "correction",
            WorkedCallsign = "N4UE",
            WorkedGrid = "FN31",
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Band = Band._20M,
            Mode = Mode.Ssb,
        });
        card.LookupDebounceDelay = TimeSpan.Zero;

        card.WorkedCallsign = "NU4E";
        await WaitUntilAsync(() => card.WorkedGrid == "EM74", TimeSpan.FromSeconds(1));
        await card.SaveCommand.ExecuteAsync(null);

        Assert.Equal("EM74", engine.LastUpdatedQso!.WorkedGrid);
    }

    [Fact]
    public async Task CorrectedCallsignReplacesSavedLookupDetailsAndClearsMissingValues()
    {
        var engine = new RecordingEngineClient();
        engine.LookupResponsesByCallsign["NU4E"] = new LookupResponse
        {
            Result = new LookupResult
            {
                State = LookupState.Found,
                Record = new CallsignRecord
                {
                    Callsign = "NU4E",
                    FirstName = "New",
                    LastName = "Operator",
                    GridSquare = "EM74",
                    Country = "New country",
                    State = "GA",
                    DxccEntityId = 291,
                    CqZone = 5,
                    ItuZone = 8,
                    DxccContinent = "NA",
                    Iota = "NA-001",
                },
            },
        };
        using var card = FullQsoCardViewModel.ForEdit(engine, new QsoRecord
        {
            LocalId = "correction",
            WorkedCallsign = "N4UE",
            WorkedOperatorCallsign = "N4UE",
            WorkedOperatorName = "Old Operator",
            WorkedGrid = "FN31",
            WorkedCountry = "Old country",
            WorkedState = "CT",
            WorkedCounty = "Old county",
            WorkedContinent = "EU",
            WorkedIota = "EU-001",
            WorkedDxcc = 1,
            WorkedCqZone = 1,
            WorkedItuZone = 1,
            Notes = "Keep this note",
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Band = Band._20M,
            Mode = Mode.Ssb,
        });

        card.WorkedCallsign = "NU4E";
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        await card.SaveCommand.ExecuteAsync(null);

        var saved = engine.LastUpdatedQso!;
        Assert.Equal("NU4E", saved.WorkedCallsign);
        Assert.Equal("NU4E", saved.WorkedOperatorCallsign);
        Assert.Equal("New Operator", saved.WorkedOperatorName);
        Assert.Equal("EM74", saved.WorkedGrid);
        Assert.Equal("New country", saved.WorkedCountry);
        Assert.Equal("GA", saved.WorkedState);
        Assert.False(saved.HasWorkedCounty);
        Assert.Equal("NA", saved.WorkedContinent);
        Assert.Equal("NA-001", saved.WorkedIota);
        Assert.Equal(291u, saved.WorkedDxcc);
        Assert.Equal(5u, saved.WorkedCqZone);
        Assert.Equal(8u, saved.WorkedItuZone);
        Assert.Equal("Keep this note", saved.Notes);
    }

    [Fact]
    public async Task CorrectedCallsignKeepsSessionEditsAndExistingDataOnLookupFailure()
    {
        var engine = new RecordingEngineClient();
        using var card = FullQsoCardViewModel.ForEdit(engine, new QsoRecord
        {
            LocalId = "correction",
            WorkedCallsign = "N4UE",
            WorkedOperatorName = "Old name",
            WorkedGrid = "FN31",
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Band = Band._20M,
            Mode = Mode.Ssb,
        });
        card.WorkedCallsign = "NU4E";
        card.WorkedGrid = "EM75";
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        Assert.Equal("Old name", card.WorkedOperatorName);
        Assert.Equal("EM75", card.WorkedGrid);

        engine.LookupResponsesByCallsign["NU4E"] = LookupWithGrid("NU4E", "EM74");
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        await card.SaveCommand.ExecuteAsync(null);
        Assert.Equal("EM75", engine.LastUpdatedQso!.WorkedGrid);
        Assert.False(engine.LastUpdatedQso.HasWorkedOperatorName);
    }

    [Fact]
    public async Task CorrectedCallsignUpdatesMatchingOperatorAndLooksUpCorrection()
    {
        var engine = new RecordingEngineClient();
        engine.LookupResponsesByCallsign["NU4E"] = LookupWithGrid("NU4E", "EM74");
        var card = FullQsoCardViewModel.ForEdit(engine, new QsoRecord
        {
            LocalId = "correction",
            WorkedCallsign = "N4UE",
            WorkedOperatorCallsign = "N4UE",
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Band = Band._20M,
            Mode = Mode.Ssb,
        });

        card.WorkedCallsign = "NU4E";
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        await card.SaveCommand.ExecuteAsync(null);

        Assert.Equal("NU4E", engine.LastLookupCallsign);
        Assert.Equal("NU4E", card.WorkedOperatorCallsign);
        Assert.Equal("EM74", card.WorkedGrid);
        Assert.Equal("NU4E", engine.LastUpdatedQso!.WorkedCallsign);
        Assert.Equal("NU4E", engine.LastUpdatedQso.WorkedOperatorCallsign);
    }

    [Fact]
    public async Task ManualLookupAppliesResultsForOperatorCallsign()
    {
        var engine = new RecordingEngineClient();
        engine.LookupResponsesByCallsign["NU4E"] = LookupWithGrid("NU4E", "EM74");
        var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine) { Callsign = "N4UE" });
        card.WorkedOperatorCallsign = "NU4E";

        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);

        Assert.Equal("NU4E", engine.LastLookupCallsign);
        Assert.Equal("EM74", card.WorkedGrid);
        Assert.Equal("Loaded NU4E.", card.LookupStatusText);
    }

    [Fact]
    public async Task ParkContactWithoutSlashKeepsItsSelectedGridOnRefresh()
    {
        var engine = new RecordingEngineClient();
        engine.LookupResponsesByCallsign["W1AW"] = LookupWithGrid("W1AW", "FN31");
        using var card = FullQsoCardViewModel.ForEdit(engine, new QsoRecord
        {
            LocalId = "at-park",
            WorkedCallsign = "W1AW",
            WorkedGrid = "FN54VH",
            PotaRefs = { "US-0001" },
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Band = Band._20M,
            Mode = Mode.Ssb,
        });
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        Assert.Equal("W1AW", engine.LastLookupCallsign);
        Assert.Equal("FN54VH", card.WorkedGrid);
    }

    [Fact]
    public async Task PortableOperatorLookupDoesNotApplyAHomeGrid()
    {
        var engine = new RecordingEngineClient();
        var result = LookupWithGrid("W1AW", "FN31");
        result.Result.QueriedCallsign = "W1AW/P";
        result.Result.Record.FirstName = "Pat";
        engine.LookupResponsesByCallsign["W1AW/P"] = result;
        using var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine) { Callsign = "K1ABC" });
        card.WorkedOperatorCallsign = "W1AW/P";

        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);

        Assert.Equal("Pat", card.WorkedOperatorName);
        Assert.Empty(card.WorkedGrid);
        await card.SaveCommand.ExecuteAsync(null);
        Assert.False(engine.LastLoggedQso!.HasWorkedGrid);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task PortableRefreshKeepsSavedGridAndRespectsManualChanges(bool unverified)
    {
        var engine = new RecordingEngineClient();
        var result = LookupWithGrid("W1AW", "FN31");
        result.Result.QueriedCallsign = "W1AW/8";
        result.Result.Record.FirstName = "Pat";
        engine.LookupResponsesByCallsign["W1AW/8"] = result;
        using var card = FullQsoCardViewModel.ForEdit(engine, new QsoRecord
        {
            LocalId = "portable",
            WorkedCallsign = "W1AW/8",
            WorkedGrid = "EN80",
            WorkedGridUnverified = unverified,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Band = Band._20M,
            Mode = Mode.Ssb,
        });

        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        Assert.Equal("Pat", card.WorkedOperatorName);
        Assert.Equal("EN80", card.WorkedGrid);
        Assert.Equal(unverified, card.IsWorkedGridUnverified);

        card.WorkedGrid = "EM79";
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        Assert.Equal("EM79", card.WorkedGrid);
        Assert.False(card.IsWorkedGridUnverified);
        card.WorkedGrid = string.Empty;
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        await card.SaveCommand.ExecuteAsync(null);
        Assert.False(engine.LastUpdatedQso!.HasWorkedGrid);
    }

    [Fact]
    public async Task ChangingOperatorImmediatelyDropsOnlyFieldsFromThePreviousLookup()
    {
        var engine = new RecordingEngineClient();
        var first = LookupWithGrid("K1OLD", "FN31");
        first.Result.Record.FirstName = "First";
        first.Result.Record.Country = "United States";
        first.Result.Record.CqZone = 5;
        engine.LookupResponsesByCallsign["K1OLD"] = first;
        using var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine) { Callsign = "W1AW" });
        card.WorkedOperatorCallsign = "K1OLD";
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        Assert.Equal("FN31", card.WorkedGrid);
        Assert.Equal("First", card.WorkedOperatorName);
        card.WorkedCountry = "Canada";
        card.WorkedCqZone = string.Empty;

        card.WorkedOperatorCallsign = "VE3NEW";
        await card.SaveCommand.ExecuteAsync(null);

        Assert.Equal("VE3NEW", engine.LastLoggedQso!.WorkedOperatorCallsign);
        Assert.False(engine.LastLoggedQso.HasWorkedOperatorName);
        Assert.False(engine.LastLoggedQso.HasWorkedGrid);
        Assert.Equal("Canada", engine.LastLoggedQso.WorkedCountry);
        Assert.False(engine.LastLoggedQso.HasWorkedCqZone);
    }

    [Fact]
    public async Task FailedRefreshRemovesOnlySuggestionsForTheCurrentCallsign()
    {
        var engine = new RecordingEngineClient();
        engine.LookupResponsesByCallsign["W1AW"] = LookupWithGrid("W1AW", "FN31");
        using var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine) { Callsign = "W1AW" });
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        Assert.Equal("FN31", card.WorkedGrid);
        card.WorkedOperatorName = "Copied on air";
        var failed = new TaskCompletionSource<LookupResponse>(TaskCreationOptions.RunContinuationsAsynchronously);
        engine.PendingLookups["W1AW"] = failed;
        var refresh = card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        failed.SetException(new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.Unavailable, "test")));
        await refresh;

        Assert.Empty(card.WorkedGrid);
        Assert.Equal("Copied on air", card.WorkedOperatorName);
        Assert.Equal("Lookup error", card.LookupStatusText);
        Assert.False(card.IsLookingUp);
    }

    [Fact]
    public async Task FailedRefreshRestoresSavedFieldsAfterMultipleSuggestions()
    {
        var engine = new RecordingEngineClient();
        var original = new QsoRecord
        {
            LocalId = "historical",
            WorkedCallsign = "K1TEST",
            WorkedGrid = "EM74",
            WorkedOperatorName = "Saved",
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
            Band = Band._20M,
            Mode = Mode.Ssb,
        };
        using var card = FullQsoCardViewModel.ForEdit(engine, original);
        foreach (var grid in new[] { "FN31", "CN87" })
        {
            var response = LookupWithGrid("K1TEST", grid);
            response.Result.Record.FirstName = "Suggestion";
            engine.LookupResponsesByCallsign["K1TEST"] = response;
            await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
            Assert.Equal(grid, card.WorkedGrid);
            Assert.Equal("Suggestion", card.WorkedOperatorName);
        }

        card.WorkedOperatorName = string.Empty;
        engine.LookupResponsesByCallsign.Clear();
        await card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        Assert.Equal("EM74", card.WorkedGrid);
        Assert.Empty(card.WorkedOperatorName);
        Assert.Contains("not found", card.LookupStatusText, StringComparison.Ordinal);
        await card.SaveCommand.ExecuteAsync(null);
        Assert.Equal("EM74", engine.LastUpdatedQso!.WorkedGrid);
        Assert.False(engine.LastUpdatedQso.HasWorkedOperatorName);
    }

    [Fact]
    public async Task ManualLookupUsesOperatorCallsignAndDiscardsObsoleteResults()
    {
        var engine = new RecordingEngineClient();
        var pending = new TaskCompletionSource<LookupResponse>(TaskCreationOptions.RunContinuationsAsynchronously);
        engine.PendingLookups["NU4E"] = pending;
        var card = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine) { Callsign = "N4UE" });
        card.WorkedOperatorCallsign = "NU4E";

        var lookup = card.LookupWorkedCallsignCommand.ExecuteAsync(null);
        Assert.Equal("NU4E", engine.LastLookupCallsign);
        card.WorkedOperatorCallsign = "K1ABC";
        pending.SetResult(LookupWithGrid("NU4E", "EM74"));
        await lookup;

        Assert.Empty(card.WorkedGrid);
        Assert.False(card.IsLookingUp);
    }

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
    public async Task EndBeforeStartKeepsTheCardOpenUntilCorrected()
    {
        var engine = new RecordingEngineClient();
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TEST" };
        var card = FullQsoCardViewModel.ForNew(engine, logger);
        card.UtcStartText = "2026-07-11 23:58:00";
        card.UtcEndText = "2026-07-11 00:02:00";
        await card.SaveCommand.ExecuteAsync(null);
        Assert.Null(engine.LastLoggedQso);
        Assert.Contains("end", card.StatusText, StringComparison.OrdinalIgnoreCase);
        Assert.Equal("2026-07-11 00:02:00", card.UtcEndText);
        card.UtcEndText = "2026-07-12 00:02:00";
        await card.SaveCommand.ExecuteAsync(null);
        Assert.NotNull(engine.LastLoggedQso);
    }

    [Fact]
    public async Task ExplicitEndTimeIsUsedWhenLoggerTimerIsRunning()
    {
        var engine = new RecordingEngineClient();
        var logger = new QsoLoggerViewModel(engine) { Callsign = "K1TEST" };
        logger.AcknowledgeQsoStartCommand.Execute(null);
        var card = FullQsoCardViewModel.ForNew(engine, logger);
        card.UtcStartText = "2026-07-11 02:24:00";
        card.UtcEndText = "2026-07-11 02:30:00";

        await card.SaveCommand.ExecuteAsync(null);

        Assert.Equal(new DateTimeOffset(2026, 7, 11, 2, 30, 0, TimeSpan.Zero),
            engine.LastLoggedQso!.UtcEndTimestamp.ToDateTimeOffset());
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
        card.AddExtraFieldCommand.Execute(null);
        card.ExtraFields[0].Key = "MYFLAG";
        card.ExtraFields[0].Value = "Y";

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
        Assert.Equal(DefaultLoggedId, card.LocalId);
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
    public void OnlyANewCardReflectsChangesToTheActiveStation()
    {
        var engine = new RecordingEngineClient();
        var original = new StationProfile
        {
            StationCallsign = "K1OLD",
            Grid = "FN31",
            County = "New Haven",
            Dxcc = 291,
            CqZone = 5,
            ItuZone = 8,
            Latitude = 41,
            Longitude = -73,
        };
        var changed = new StationProfile { StationCallsign = "K7NEW", Grid = "CN87" };
        using var draft = FullQsoCardViewModel.ForNew(engine, new QsoLoggerViewModel(engine), original);
        draft.Comment = "Preserve my draft";
        draft.RefreshStationPreview(changed);
        Assert.Equal("K7NEW", draft.StationCallsign);
        Assert.Equal("K7NEW", draft.SnapshotStationCallsign);
        Assert.Equal("CN87", draft.SnapshotGrid);
        Assert.Empty(draft.SnapshotCounty);
        Assert.Empty(draft.SnapshotDxcc);
        Assert.Empty(draft.SnapshotCqZone);
        Assert.Empty(draft.SnapshotItuZone);
        Assert.Empty(draft.SnapshotLatitude);
        Assert.Empty(draft.SnapshotLongitude);
        Assert.Equal("Preserve my draft", draft.Comment);

        using var saved = FullQsoCardViewModel.ForEdit(engine, new QsoRecord
        {
            StationCallsign = original.StationCallsign,
            StationSnapshot = new StationSnapshot { StationCallsign = original.StationCallsign, Grid = original.Grid },
        });
        saved.RefreshStationPreview(changed);
        Assert.Equal("K1OLD", saved.StationCallsign);
        Assert.Equal("K1OLD", saved.SnapshotStationCallsign);
        Assert.Equal("FN31", saved.SnapshotGrid);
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
        card.ExtraFields[0].Value = "2";
        card.AddExtraFieldCommand.Execute(null);
        card.ExtraFields[1].Key = "NEW";
        card.ExtraFields[1].Value = "3";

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
        public int LegacyUpdateCalls { get; private set; }
        public QsoRecord? LastMergeBase { get; private set; }
        public Grpc.Core.RpcException? MergeException { get; init; }
        public TaskCompletionSource<MergeQsoUpdateResponse>? PendingMerge { get; set; }
        public TaskCompletionSource<LogQsoOnceResponse>? PendingLog { get; set; }
        public Grpc.Core.RpcException? LogException { get; set; }
        public LogQsoOnceResponse? LogResponseOverride { get; set; }
        public LogQsoOnceQsoState CreateState { get; init; } = LogQsoOnceQsoState.Active;
        public LogQsoOnceRequest? LastLogRequest { get; private set; }
        public int LogCalls { get; private set; }
        public QsoMergeConflict? Conflict { get; init; }
        public MergeQsoUpdateResponse? ResolveResponse { get; init; }
        public QsoRecord? LastResolveBase { get; private set; }
        public QsoRecord? LastResolveDraft { get; private set; }
        public QsoRecord? LastResolveCurrent { get; private set; }
        public List<QsoMergeResolution> LastResolutions { get; } = [];
        public int ResolveCalls { get; private set; }

        public Task<MergeQsoUpdateResponse> MergeQsoUpdateAsync(QsoRecord baseQso, QsoRecord qso, bool syncToQrz = false, CancellationToken ct = default)
        {
            LastMergeBase = baseQso.Clone();
            LastUpdatedQso = qso.Clone();
            if (MergeException is not null)
            {
                throw MergeException;
            }
            if (PendingMerge is not null)
            {
                return PendingMerge.Task;
            }
            if (Conflict is not null)
            {
                return Task.FromResult(new MergeQsoUpdateResponse { Conflict = Conflict.Clone() });
            }
            if (!UpdateResponse.Success)
            {
                throw new Grpc.Core.RpcException(new Grpc.Core.Status(Grpc.Core.StatusCode.NotFound, UpdateResponse.Error));
            }
            return Task.FromResult(new MergeQsoUpdateResponse { Qso = qso.Clone() });
        }

        public Task<MergeQsoUpdateResponse> ResolveQsoUpdateAsync(QsoRecord baseQso, QsoRecord qso, QsoRecord currentQso, IReadOnlyList<QsoMergeResolution> resolutions, bool syncToQrz = false, CancellationToken ct = default)
        {
            ResolveCalls++;
            LastResolveBase = baseQso.Clone();
            LastResolveDraft = qso.Clone();
            LastResolveCurrent = currentQso.Clone();
            LastResolutions.AddRange(resolutions.Select(static resolution => resolution.Clone()));
            return Task.FromResult(ResolveResponse?.Clone() ?? new MergeQsoUpdateResponse { Qso = qso.Clone() });
        }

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
            LegacyUpdateCalls++;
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
            throw new InvalidOperationException("Unsafe logging must not be used.");
        }

        public Task<GetLogbookIdentityResponse> GetLogbookIdentityAsync(CancellationToken ct = default) =>
            Task.FromResult(new GetLogbookIdentityResponse { LogbookId = "test-logbook" });

        public Task<LogQsoOnceResponse> LogQsoOnceAsync(LogQsoOnceRequest request, CancellationToken ct = default)
        {
            LogCalls++;
            LastLogRequest = request.Clone();
            LastLoggedQso = request.Qso.Clone();
            if (LogException is not null)
            {
                throw LogException;
            }
            return PendingLog?.Task ?? Task.FromResult(LogResponseOverride?.Clone() ?? new LogQsoOnceResponse { LocalId = DefaultLoggedId, Disposition = LogQsoOnceDisposition.Inserted, QsoState = CreateState, QrzSyncState = LogQsoOnceSyncState.NotRequested, LotwSyncState = LogQsoOnceSyncState.NotRequested });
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
