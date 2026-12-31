using System.Diagnostics.CodeAnalysis;
using System.Reflection;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Engine.DotNet.Lotw;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;
using QsoRipper.Engine.Storage.Sqlite;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class ManagedLogQsoOnceTests
{
    [Theory]
    [InlineData("utc_end_timestamp")]
    [InlineData("frequency_hz")]
    [InlineData("frequency_rx_hz")]
    [InlineData("frequency_khz")]
    [InlineData("frequency_rx_khz")]
    public async Task InconsistentContactIsRejectedBeforeInsertAndOnReplay(string field)
    {
        var storage = new MemoryStorage();
        var state = CreateState(storage);
        var request = Request(state.GetLogbookIdentity().LogbookId);
        var qso = request.Qso;
        qso.BandRx = Band._2M;
        switch (field)
        {
            case "utc_end_timestamp":
                qso.UtcEndTimestamp = qso.UtcTimestamp.Clone();
                qso.UtcTimestamp.Nanos = 1;
                break;
            case "frequency_hz":
                qso.FrequencyHz = 7_100_000;
                break;
            case "frequency_rx_hz":
                qso.FrequencyRxHz = 435_000_000;
                break;
#pragma warning disable CS0612
            case "frequency_khz":
                qso.FrequencyKhz = 7_100;
                break;
            case "frequency_rx_khz":
                qso.FrequencyRxKhz = 435_000;
                break;
#pragma warning restore CS0612
        }
        var error = Assert.Throws<InvalidOperationException>(() => state.LogQso(new LogQsoRequest { Qso = qso }));
        Assert.Contains(field, error.Message, StringComparison.Ordinal);
        var response = state.LogQsoOnce(request);
        Assert.Equal(LogQsoOnceDisposition.Rejected, response.Disposition);
        Assert.Equal(response, state.LogQsoOnce(request.Clone()));
        Assert.Empty(await storage.Logbook.ListQsosAsync(new QsoListQuery()));
    }

    [Fact]
    public void FrequencyValidationUsesExactHzAndAllowsUnmappedValues()
    {
        var state = CreateState(new MemoryStorage());
        var qso = Request(state.GetLogbookIdentity().LogbookId).Qso;
        qso.UtcEndTimestamp = qso.UtcTimestamp.Clone();
        qso.FrequencyHz = 14_074_123;
        qso.FrequencyRxHz = 435_000_000;
#pragma warning disable CS0612
        qso.FrequencyKhz = 7_100;
        qso.FrequencyRxKhz = ulong.MaxValue;
#pragma warning restore CS0612
        var request = new LogQsoRequest { Qso = qso };
        var id = state.LogQso(request).LocalId;
        Assert.Equal(Band.Unspecified, state.GetQso(id)!.BandRx);
        qso.FrequencyHz = 15_000_000;
        Assert.NotEmpty(state.LogQso(request).LocalId);
        qso.FrequencyHz = 0;
        Assert.Contains("frequency_hz", Assert.Throws<InvalidOperationException>(() => state.LogQso(request)).Message, StringComparison.Ordinal);
        qso.FrequencyHz = 14_000_000;
        qso.ClearFrequencyRxHz();
        Assert.Contains("frequency_rx_khz", Assert.Throws<InvalidOperationException>(() => state.LogQso(request)).Message, StringComparison.Ordinal);
#pragma warning disable CS0612
        qso.ClearFrequencyRxKhz();
#pragma warning restore CS0612
        qso.BandRx = (Band)99999;
        Assert.Contains("band_rx", Assert.Throws<InvalidOperationException>(() => state.LogQso(request)).Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task CrossBandSatelliteContactAndLegacyEditsRemainPossible()
    {
        var storage = new MemoryStorage();
        var state = CreateState(storage);
        var request = Request(state.GetLogbookIdentity().LogbookId);
        var qso = request.Qso;
        qso.UtcEndTimestamp = qso.UtcTimestamp.Clone();
        qso.UtcTimestamp.Seconds--;
        qso.PropMode = "SAT";
        qso.Band = Band._2M;
        qso.FrequencyHz = 145_900_001;
        qso.BandRx = Band._70Cm;
        qso.FrequencyRxHz = 435_100_002;
        qso.RstSent = new RstReport { Raw = "-10" };
        var id = state.LogQsoOnce(request).LocalId;
        var legacy = state.GetQso(id)!;
        legacy.UtcEndTimestamp.Seconds -= 60;
        legacy.FrequencyHz = 7_100_000;
        await storage.Logbook.UpdateQsoAsync(legacy);
        var draft = legacy.Clone();
        draft.Comment = "corrected";
        var result = state.MergeQsoUpdate(new MergeQsoUpdateRequest { BaseQso = legacy, Qso = draft });
        Assert.Equal(legacy.UtcEndTimestamp, result.Qso.UtcEndTimestamp);
        Assert.Equal(legacy.FrequencyHz, result.Qso.FrequencyHz);
        draft.FrequencyHz++;
        Assert.Throws<InvalidOperationException>(() => state.UpdateQso(new UpdateQsoRequest { Qso = draft }));
        draft.FrequencyHz = 145_900_001;
        draft.UtcEndTimestamp.Seconds++;
        Assert.Throws<InvalidOperationException>(() => state.MergeQsoUpdate(new MergeQsoUpdateRequest { BaseQso = result.Qso, Qso = draft }));
        draft.UtcEndTimestamp = draft.UtcTimestamp.Clone();
        Assert.True(state.UpdateQso(new UpdateQsoRequest { Qso = draft }).Success);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task CompareAndSwapDetectsOptionalPresenceAndExactDoubleBits(bool sqlite)
    {
        IEngineStorage storage = sqlite ? new SqliteStorageBuilder().InMemory().Build() : new MemoryStorage();
        try
        {
            var original = new QsoRecord { LocalId = Guid.NewGuid().ToString(), WorkedCallsign = "K1ABC" };
            await storage.Logbook.InsertQsoAsync(original);
            var stale = original.Clone();
            var current = original.Clone();
            current.Comment = "";
            await storage.Logbook.UpdateQsoAsync(current);
            Assert.False(await storage.Logbook.UpdateQsoIfUnchangedAsync(stale, stale.Clone()));

            stale = current.Clone();
            stale.WorkedLatitude = 0.0;
            current = stale.Clone();
            current.WorkedLatitude = -0.0;
            await storage.Logbook.UpdateQsoAsync(current);
            Assert.False(await storage.Logbook.UpdateQsoIfUnchangedAsync(stale, stale.Clone()));

            stale.WorkedLatitude = BitConverter.Int64BitsToDouble(unchecked((long)0x7ff8000000000001));
            current.WorkedLatitude = BitConverter.Int64BitsToDouble(unchecked((long)0x7ff8000000000002));
            await storage.Logbook.UpdateQsoAsync(current);
            Assert.False(await storage.Logbook.UpdateQsoIfUnchangedAsync(stale, stale.Clone()));

            var withUnknown = QsoRecord.Parser.ParseFrom(current.ToByteArray().Concat(new byte[] { 0xC0, 0x0C, 0x01 }).ToArray());
            await storage.Logbook.UpdateQsoAsync(withUnknown);
            Assert.False(await storage.Logbook.UpdateQsoIfUnchangedAsync(current, current.Clone()));

            withUnknown.ExtraFields["B"] = "2";
            withUnknown.ExtraFields["A"] = "1";
            await storage.Logbook.UpdateQsoAsync(withUnknown);
            var reordered = withUnknown.Clone();
            reordered.ExtraFields.Clear();
            reordered.ExtraFields["A"] = "1";
            reordered.ExtraFields["B"] = "2";
            Assert.True(await storage.Logbook.UpdateQsoIfUnchangedAsync(reordered, reordered.Clone()));
        }
        finally
        {
            (storage as IDisposable)?.Dispose();
        }
    }
    [Fact]
    public async Task NewNonfiniteCoordinatesAreRejectedByBothCreateMethods()
    {
        var storage = new MemoryStorage();
        var state = CreateState(storage);
        var request = Request(state.GetLogbookIdentity().LogbookId);
        request.Qso.WorkedLatitude = double.NaN;
        Assert.Throws<InvalidOperationException>(() => state.LogQso(new LogQsoRequest { Qso = request.Qso }));
        var response = await new ManagedLogbookGrpcService(state).LogQsoOnce(request, null!);
        Assert.Equal(LogQsoOnceDisposition.Rejected, response.Disposition);
        Assert.Equal(response, state.LogQsoOnce(request.Clone()));
        Assert.Empty(await storage.Logbook.ListQsosAsync(new QsoListQuery()));
        var changed = request.Clone();
        changed.Qso.Comment = "different";
        Assert.Throws<LogQsoOperationMismatchException>(() => state.LogQsoOnce(changed));
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task MemoryCreateAndRejectionRespectFirstDecision(bool rejectionWins)
    {
        var store = new MemoryStorage();
        var identity = await store.GetLogbookIdentityAsync();
        Assert.Null(await store.GetLogQsoOperationAsync("operation"));
        var qso = new QsoRecord { LocalId = "qso-1", WorkedCallsign = "K1ABC" };
        LogQsoOperation rejection;
        LogQsoOnceInsertResult insertion;
        if (rejectionWins)
        {
            rejection = await store.RejectLogQsoOnceAsync(identity, "operation", [1]);
            insertion = await store.InsertLogQsoOnceAsync(identity, "operation", [1], qso, 1, 1);
        }
        else
        {
            insertion = await store.InsertLogQsoOnceAsync(identity, "operation", [1], qso, 1, 1);
            rejection = await store.RejectLogQsoOnceAsync(identity, "operation", [1]);
        }
        Assert.Equal(rejection.LocalId, insertion.Operation.LocalId);
        Assert.Equal(!rejectionWins, insertion.Inserted);
        Assert.Equal(rejectionWins ? 0 : 1, (await store.ListQsosAsync(new QsoListQuery())).Count);
        await Assert.ThrowsAsync<LogQsoOperationMismatchException>(async () =>
            await store.RejectLogQsoOnceAsync(identity, "operation", [2]));
        await Assert.ThrowsAsync<LogbookIdentityMismatchException>(async () =>
            await store.RejectLogQsoOnceAsync("other", "operation", [1]));
    }

    [Fact]
    public async Task MemoryCreateReservesEmptyLocalIdForRejection()
    {
        var store = new MemoryStorage();
        var identity = await store.GetLogbookIdentityAsync();
        await Assert.ThrowsAsync<ArgumentException>(async () =>
            await store.InsertLogQsoOnceAsync(identity, "operation", [1], new QsoRecord(), 1, 1));
        Assert.Null(await store.GetLogQsoOperationAsync("operation"));
        Assert.Empty(await store.ListQsosAsync(new QsoListQuery()));
    }

    [Fact]
    public async Task MissingStationRemainsRetryableAfterStationIsSet()
    {
        var storage = new MemoryStorage();
        var state = CreateState(storage);
        var request = Request(state.GetLogbookIdentity().LogbookId);
        state.ClearSessionStationProfileOverride();

        Assert.Throws<NoActiveStationProfileException>(() => state.LogQsoOnce(request));
        state.SetSessionStationProfileOverride(new StationProfile { StationCallsign = "K7TST", ProfileName = "Test" });
        Assert.Equal(LogQsoOnceDisposition.Inserted, state.LogQsoOnce(request).Disposition);
        Assert.Single(await storage.Logbook.ListQsosAsync(new QsoListQuery()));
    }

    [Fact]
    public async Task LegacyNonfiniteCoordinateCanRemainButCannotBeChangedToAnotherNonfiniteValue()
    {
        var storage = new MemoryStorage();
        var state = CreateState(storage);
        var request = Request(state.GetLogbookIdentity().LogbookId);
        var id = state.LogQso(new LogQsoRequest { Qso = request.Qso }).LocalId;
        var record = (await storage.Logbook.GetQsoAsync(id))!;
        record.WorkedLongitude = double.NaN;
        await storage.Logbook.UpdateQsoAsync(record);
        var edit = record.Clone();
        edit.Comment = "updated";
        state.UpdateQso(new UpdateQsoRequest { Qso = edit });
        Assert.True(double.IsNaN((await storage.Logbook.GetQsoAsync(id))!.WorkedLongitude));
        edit.WorkedLongitude = BitConverter.Int64BitsToDouble(unchecked((long)0x7ff8000000000001));
        Assert.Throws<InvalidOperationException>(() => state.UpdateQso(new UpdateQsoRequest { Qso = edit }));
        edit.WorkedLongitude = double.PositiveInfinity;
        Assert.Throws<InvalidOperationException>(() => state.UpdateQso(new UpdateQsoRequest { Qso = edit }));
    }

    [Fact]
    public async Task ProtectedEditPreservesLegacyNonfiniteCoordinateAndRejectsNewValue()
    {
        var storage = new MemoryStorage();
        var state = CreateState(storage);
        var request = Request(state.GetLogbookIdentity().LogbookId);
        var id = state.LogQso(new LogQsoRequest { Qso = request.Qso }).LocalId;
        var original = (await storage.Logbook.GetQsoAsync(id))!;
        original.WorkedLatitude = double.NaN;
        await storage.Logbook.UpdateQsoAsync(original);
        var draft = original.Clone();
        draft.Comment = "updated";
        var result = state.MergeQsoUpdate(new MergeQsoUpdateRequest { BaseQso = original, Qso = draft });
        Assert.True(double.IsNaN(result.Qso.WorkedLatitude));
        var updated = result.Qso.Clone();
        updated.WorkedLatitude = double.NegativeInfinity;
        Assert.Throws<InvalidOperationException>(() => state.MergeQsoUpdate(new MergeQsoUpdateRequest { BaseQso = result.Qso, Qso = updated }));
    }

    [Fact]
    public async Task ProtectedResolutionDetectsChangesToOptionalPresence()
    {
        var storage = new MemoryStorage();
        var state = CreateState(storage);
        var request = Request(state.GetLogbookIdentity().LogbookId);
        var id = state.LogQso(new LogQsoRequest { Qso = request.Qso }).LocalId;
        var original = (await storage.Logbook.GetQsoAsync(id))!;
        var draft = original.Clone();
        draft.Notes = "draft";
        var current = original.Clone();
        current.Comment = "";
        await storage.Logbook.UpdateQsoAsync(current);
        var response = state.MergeQsoUpdate(new MergeQsoUpdateRequest
        {
            BaseQso = original,
            Qso = draft,
            ResolutionCurrent = original.Clone(),
        });
        Assert.NotNull(response.Conflict);
        Assert.True(response.Conflict.CurrentQso.HasComment);
        Assert.False((await storage.Logbook.GetQsoAsync(id))!.HasNotes);
    }
    [Fact]
    public async Task FailureAfterCommitReturnsSafeUncertainStatus()
    {
        var underlying = new MemoryStorage();
        var proxy = DispatchProxy.Create<ILogbookStore, MissingCommittedOperationProxy>();
        ((MissingCommittedOperationProxy)proxy).Inner = underlying;
        var state = CreateState(new StorageWithProxy(underlying, proxy));
        var request = Request(state.GetLogbookIdentity().LogbookId);
        var service = new ManagedLogbookGrpcService(state);

        var error = await Assert.ThrowsAsync<RpcException>(() => service.LogQsoOnce(request, null!));
        Assert.Equal(StatusCode.Internal, error.StatusCode);
        Assert.DoesNotContain("Saved operation", error.Status.Detail, StringComparison.Ordinal);
        Assert.Single(await underlying.Logbook.ListQsosAsync(new QsoListQuery()));
        Assert.NotNull(await underlying.Logbook.GetLogQsoOperationAsync(request.OperationId));
        var retry = CreateState(underlying).LogQsoOnce(request);
        Assert.Equal(LogQsoOnceDisposition.Replayed, retry.Disposition);
        Assert.Single(await underlying.Logbook.ListQsosAsync(new QsoListQuery()));
    }

    private sealed class StorageWithProxy(MemoryStorage inner, ILogbookStore logbook) : IEngineStorage
    {
        public ILogbookStore Logbook => logbook;
        public ILookupSnapshotStore LookupSnapshots => inner.LookupSnapshots;
        public string BackendName => inner.BackendName;
    }
    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task NewQsoIgnoresCallerDeletionState(bool once)
    {
        var storage = new MemoryStorage();
        var state = CreateState(storage);
        var request = Request(state.GetLogbookIdentity().LogbookId);
        request.Qso.DeletedAt = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow);
        request.Qso.PendingRemoteDelete = true;
        var id = once ? state.LogQsoOnce(request).LocalId : state.LogQso(new LogQsoRequest { Qso = request.Qso }).LocalId;
        var saved = await storage.Logbook.GetQsoAsync(id);
        Assert.NotNull(saved);
        Assert.Null(saved.DeletedAt);
        Assert.False(saved.PendingRemoteDelete);
    }

    [Fact]
    public async Task ConcurrentRequestsCreateOnlyOneQso()
    {
        var storage = new MemoryStorage();
        var firstState = CreateState(storage);
        var secondState = CreateState(storage);
        var request = Request(firstState.GetLogbookIdentity().LogbookId);
        var first = Task.Run(() => firstState.LogQsoOnce(request.Clone()));
        var second = Task.Run(() => secondState.LogQsoOnce(request.Clone()));
        var responses = await Task.WhenAll(first, second);

        Assert.Equal(responses[0].LocalId, responses[1].LocalId);
        Assert.Single(responses, item => item.Disposition == LogQsoOnceDisposition.Inserted);
        Assert.Single(responses, item => item.Disposition == LogQsoOnceDisposition.Replayed);
        Assert.Single(await storage.Logbook.ListQsosAsync(new QsoRipper.Engine.Storage.QsoListQuery()));
    }

    [Fact]
    public async Task RetryReturnsOriginalEvenAfterDeleteAndPurge()
    {
        var storage = new MemoryStorage();
        var state = CreateState(storage);
        var identity = state.GetLogbookIdentity().LogbookId;
        var request = Request(identity);

        var first = state.LogQsoOnce(request);
        var replay = state.LogQsoOnce(request.Clone());
        Assert.Equal(LogQsoOnceDisposition.Inserted, first.Disposition);
        Assert.Equal(LogQsoOnceDisposition.Replayed, replay.Disposition);
        Assert.Equal(first.LocalId, replay.LocalId);
        Assert.Equal(LogQsoOnceQsoState.Active, replay.QsoState);
        Assert.Single(await storage.Logbook.ListQsosAsync(new QsoRipper.Engine.Storage.QsoListQuery()));

        var record = await storage.Logbook.GetQsoAsync(first.LocalId);
        Assert.NotNull(record);
        record.QrzLogid = "remote-test-id";
        await storage.Logbook.UpdateQsoAsync(record);
        Assert.Equal("remote-test-id", state.LogQsoOnce(request.Clone()).QrzLogid);

        await storage.Logbook.SoftDeleteQsoAsync(first.LocalId, DateTimeOffset.UtcNow, false);
        Assert.Equal(LogQsoOnceQsoState.Deleted, state.LogQsoOnce(request.Clone()).QsoState);
        await storage.Logbook.PurgeDeletedQsosAsync([first.LocalId], null);
        var purged = state.LogQsoOnce(request.Clone());
        Assert.Equal(first.LocalId, purged.LocalId);
        Assert.Equal(LogQsoOnceQsoState.Purged, purged.QsoState);
        Assert.False(purged.HasQrzLogid);
    }

    [Fact]
    public async Task ChangedRequestAndDifferentLogbookFailBeforeWrite()
    {
        var storage = new MemoryStorage();
        var state = CreateState(storage);
        var request = Request(state.GetLogbookIdentity().LogbookId);
        state.LogQsoOnce(request);
        var changed = request.Clone();
        changed.Qso.Comment = "different";
        var service = new ManagedLogbookGrpcService(state);
        var mismatch = await Assert.ThrowsAsync<RpcException>(() => service.LogQsoOnce(changed, null!));
        Assert.Equal(StatusCode.AlreadyExists, mismatch.StatusCode);
        changed = request.Clone();
        changed.ExpectedLogbookId = Guid.NewGuid().ToString("D");
        mismatch = await Assert.ThrowsAsync<RpcException>(() => service.LogQsoOnce(changed, null!));
        Assert.Equal(StatusCode.FailedPrecondition, mismatch.StatusCode);
        Assert.Single(await storage.Logbook.ListQsosAsync(new QsoRipper.Engine.Storage.QsoListQuery()));
    }

    [Fact]
    public async Task ReplayDoesNotRequireActiveStationAndNeverRepeatsRemoteSync()
    {
        var storage = new MemoryStorage();
        var state = CreateState(storage);
        var request = Request(state.GetLogbookIdentity().LogbookId);
        request.SyncToQrz = true;
        var first = state.LogQsoOnce(request);
        state.ClearSessionStationProfileOverride();
        var replay = state.LogQsoOnce(request.Clone());
        Assert.Equal(first.LocalId, replay.LocalId);
        Assert.Equal(LogQsoOnceSyncState.Failed, replay.QrzSyncState);
        Assert.Equal(LogQsoOnceSyncState.NotRequested, replay.LotwSyncState);
        Assert.False(await storage.Logbook.HasUnresolvedCreateSyncAsync(first.LocalId, CreateSyncProvider.Qrz));
        Assert.Empty(await storage.Logbook.ListUploadClaimsAsync());
    }

    [Fact]
    public async Task PendingRemoteStateIsReportedAsUnknownOnReplay()
    {
        var storage = new MemoryStorage();
        var state = CreateState(storage);
        var request = Request(state.GetLogbookIdentity().LogbookId);
        request.SyncToQrz = true;
        var storedQso = request.Qso.Clone();
        storedQso.LocalId = "test-id";
        await storage.Logbook.InsertLogQsoOnceAsync(request.ExpectedLogbookId, request.OperationId,
            CanonicalQsoDigest.Compute(request.Qso, request.SyncToQrz, request.SyncToLotw), storedQso,
            (int)LogQsoOnceSyncState.Pending, (int)LogQsoOnceSyncState.NotRequested);

        var replay = state.LogQsoOnce(request.Clone());
        Assert.Equal("test-id", replay.LocalId);
        Assert.Equal(LogQsoOnceSyncState.Unknown, replay.QrzSyncState);
    }

    [Fact]
    public async Task LotwUpdateAndMergeRetainNewExclusionWhenAnEarlierAttemptFinishes()
    {
        var storage = new MemoryStorage();
        var api = new AcceptedLotwApi();
        var path = Path.Combine(Path.GetTempPath(), $"qso-once-{Guid.NewGuid():N}", "config.toml");
        var state = new ManagedEngineState(path, storage, null, null, null, null, null, null, null, lotwApi: api);
        state.SetSessionStationProfileOverride(new StationProfile { StationCallsign = "K7TST", ProfileName = "Test" });
        foreach (var merge in new[] { false, true })
        {
            var original = Request(state.GetLogbookIdentity().LogbookId).Qso;
            var logged = state.LogQso(new LogQsoRequest { Qso = original });
            var local = state.GetQso(logged.LocalId)!;
            var claim = await storage.BeginUploadClaimAsync(local, CreateSyncProvider.Lotw, null);
            Assert.NotNull(claim);
            var edit = local.Clone();
            edit.Notes = "Operator correction";
            edit.LotwSentStatus = QslStatus.Ignore;
            var sent = merge
                ? state.MergeQsoUpdate(new MergeQsoUpdateRequest { BaseQso = local, Qso = edit, SyncToLotw = true }).LotwSyncSuccess
                : state.UpdateQso(new UpdateQsoRequest { Qso = edit, SyncToLotw = true }).LotwSyncSuccess;
            Assert.False(sent);
            Assert.Equal(QslStatus.Ignore, state.GetQso(logged.LocalId)!.LotwSentStatus);
            await storage.CompleteUploadClaimAsync(claim, null);
            var saved = state.GetQso(logged.LocalId)!;
            Assert.NotNull(saved.LotwSentDate);
            Assert.Equal(QslStatus.Ignore, saved.LotwSentStatus);
            Assert.False(UploadClaimMetadata.IsEligible(saved, CreateSyncProvider.Lotw));
        }
        Assert.Equal(0, api.UploadCount);
    }

    [Fact]
    public async Task LotwExclusionSurvivesCreateReplayAndEditWithoutTrustingConfirmationFields()
    {
        var storage = new MemoryStorage();
        var api = new AcceptedLotwApi();
        var path = Path.Combine(Path.GetTempPath(), $"qso-once-{Guid.NewGuid():N}", "config.toml");
        var state = new ManagedEngineState(path, storage, null, null, null, null, null, null, null, lotwApi: api);
        state.SetSessionStationProfileOverride(new StationProfile { StationCallsign = "K7TST", ProfileName = "Test" });
        var request = Request(state.GetLogbookIdentity().LogbookId);
        request.SyncToLotw = true;
        request.Qso.LotwSentStatus = QslStatus.Ignore;
        request.Qso.LotwReceived = true;
        request.Qso.LotwSyncStatus = LotwSyncStatus.Confirmed;
        var once = state.LogQsoOnce(request);
        Assert.Equal(LogQsoOnceSyncState.Failed, once.LotwSyncState);
        Assert.Equal(LogQsoOnceSyncState.Failed, state.LogQsoOnce(request).LotwSyncState);
        var saved = state.GetQso(once.LocalId)!;
        Assert.Equal(QslStatus.Ignore, saved.LotwSentStatus);
        Assert.False(saved.HasLotwReceived);
        saved.LotwSentStatus = QslStatus.Unspecified;
        saved.Notes = "Updated notes";
        var edit = state.UpdateQso(new UpdateQsoRequest { Qso = saved, SyncToLotw = true });
        Assert.True(edit.Success);
        Assert.False(edit.LotwSyncSuccess);
        Assert.Equal(QslStatus.Ignore, state.GetQso(once.LocalId)!.LotwSentStatus);

        request.Qso.LotwSentStatus = QslStatus.Unspecified;
        request.Qso.LotwSent = false;
        var logged = state.LogQso(new LogQsoRequest { Qso = request.Qso, SyncToLotw = true });
        Assert.False(logged.LotwSyncSuccess);
        Assert.Equal(QslStatus.No, state.GetQso(logged.LocalId)!.LotwSentStatus);
        Assert.Empty(await storage.ListUploadClaimsAsync());
        Assert.Equal(0, api.UploadCount);
    }

    [Fact]
    public async Task AcceptedLotwUploadWithUnwrittenMetadataRemainsUnknown()
    {
        var underlying = new MemoryStorage();
        var proxy = DispatchProxy.Create<ILogbookStore, UploadConflictProxy>();
        ((UploadConflictProxy)proxy).Inner = underlying.Logbook;
        var api = new AcceptedLotwApi();
        var path = Path.Combine(Path.GetTempPath(), $"qso-once-{Guid.NewGuid():N}", "config.toml");
        var state = new ManagedEngineState(path, new StorageWithProxy(underlying, proxy),
            null, null, null, null, null, null, null, lotwApi: api);
        state.SetSessionStationProfileOverride(new StationProfile { StationCallsign = "K7TST", ProfileName = "Test" });
        var request = Request(state.GetLogbookIdentity().LogbookId);
        request.SyncToLotw = true;

        var first = state.LogQsoOnce(request);
        var replay = state.LogQsoOnce(request.Clone());

        Assert.Equal(LogQsoOnceSyncState.Unknown, first.LotwSyncState);
        Assert.Equal(LogQsoOnceSyncState.Unknown, replay.LotwSyncState);
        Assert.True(await underlying.Logbook.HasUnresolvedCreateSyncAsync(first.LocalId, CreateSyncProvider.Lotw));
        Assert.Equal(1, api.UploadCount);
    }

    [Fact]
    public async Task LotwFailedStartCompletesCreateAndOnlyAnExplicitSyncRetries()
    {
        var store = new MemoryStorage();
        var api = new AcceptedLotwApi { CannotStart = true };
        var path = Path.Combine(Path.GetTempPath(), $"qso-once-{Guid.NewGuid():N}", "config.toml");
        var state = new ManagedEngineState(path, store, null, null, null, null, null, null, null, lotwApi: api);
        state.SetSessionStationProfileOverride(new StationProfile { StationCallsign = "K7TST", ProfileName = "Test" });
        var request = Request(state.GetLogbookIdentity().LogbookId);
        request.SyncToLotw = true;
        var first = state.LogQsoOnce(request);
        Assert.Equal(LogQsoOnceSyncState.Failed, first.LotwSyncState);
        Assert.True(first.HasLotwSyncError);
        Assert.Equal(LotwSyncStatus.Failed, state.GetQso(first.LocalId)!.LotwSyncStatus);
        Assert.Empty(await store.ListUploadClaimsAsync());
        api.CannotStart = false;
        Assert.Equal(LogQsoOnceSyncState.Failed, state.LogQsoOnce(request).LotwSyncState);
        Assert.Equal(1, api.UploadCount);
        var retry = state.SyncWithLotw(new SyncWithLotwRequest { Upload = true, Download = false }, CancellationToken.None);
        Assert.Equal(1U, retry.UploadedRecords);
        Assert.Equal(2, api.UploadCount);
    }

    private sealed class AcceptedLotwApi : ILotwApi
    {
        public bool CannotStart { get; set; }
        public int UploadCount { get; private set; }

        public Task<int> UploadQsosAsync(IReadOnlyList<QsoRecord> qsos, CancellationToken cancellationToken)
        {
            UploadCount++;
            if (CannotStart)
            {
                throw new LotwNotSentException("TQSL did not start.");
            }
            return Task.FromResult(qsos.Count);
        }

        public Task<LotwReport> FetchConfirmationsAsync(string? since, CancellationToken cancellationToken) =>
            Task.FromResult(new LotwReport([], null));
    }

    private static ManagedEngineState CreateState(IEngineStorage storage)
    {
        var path = Path.Combine(Path.GetTempPath(), $"qso-once-{Guid.NewGuid():N}", "config.toml");
        var state = new ManagedEngineState(path, storage);
        state.SetSessionStationProfileOverride(new StationProfile { StationCallsign = "K7TST", ProfileName = "Test" });
        return state;
    }

    private static LogQsoOnceRequest Request(string identity) => new()
    {
        OperationId = Guid.NewGuid().ToString("D"),
        ExpectedLogbookId = identity,
        Qso = new QsoRecord
        {
            WorkedCallsign = "W1AW",
            Band = Band._20M,
            Mode = Mode.Cw,
            UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.Parse("2026-01-01T00:00:00Z", System.Globalization.CultureInfo.InvariantCulture)),
        },
    };
}

public class MissingCommittedOperationProxy : DispatchProxy
{
    public required ILogbookStore Inner { get; set; }
    private bool _committed;

    [SuppressMessage("Reliability", "CA2012:Use ValueTasks correctly", Justification = "DispatchProxy returns the boxed result to the original caller.")]
    protected override object? Invoke(MethodInfo? targetMethod, object?[]? args)
    {
        ArgumentNullException.ThrowIfNull(targetMethod);
        if (targetMethod.Name == nameof(ILogbookStore.GetLogQsoOperationAsync) && _committed)
        {
            return ValueTask.FromResult<LogQsoOperation?>(null);
        }
        var result = targetMethod.Invoke(Inner, args);
        if (targetMethod.Name == nameof(ILogbookStore.InsertLogQsoOnceAsync))
        {
            _committed = true;
        }
        return result;
    }
}
