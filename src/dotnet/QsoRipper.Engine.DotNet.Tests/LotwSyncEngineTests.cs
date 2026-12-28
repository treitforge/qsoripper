using System.Diagnostics.CodeAnalysis;
using System.Globalization;
using System.Reflection;
using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;
using QsoRipper.Engine.DotNet.Lotw;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class LotwSyncEngineTests
{
    [Fact]
    public async Task BatchUploadsContactsThatShareGuardStripes()
    {
        var storage = new MemoryStorage();
        for (var index = 0; index < 150; index++)
        {
            await storage.InsertQsoAsync(CreateQso($"id-{index}", "KC7AVA", "N7XAK", ParseUtc("2026-08-08T02:50:00Z")));
        }
        var api = new FakeLotwApi(new LotwReport([], null));
        var engine = new LotwSyncEngine(api, storage);
        var result = await engine.SyncAsync(false, true, false, CancellationToken.None);
        Assert.Equal(150, result.UploadedRecords);
        Assert.Null(result.ErrorSummary);
        Assert.Empty(await storage.ListUploadClaimsAsync());
    }
    [Fact]
    public async Task ConcurrentBulkAndSingleUploadsSendTheQsoOnce()
    {
        var storage = new MemoryStorage();
        var qso = CreateQso("local-1", "KC7AVA", "N7XAK", ParseUtc("2026-08-08T02:50:00Z"));
        await storage.Logbook.InsertQsoAsync(qso);
        var api = new BlockingLotwApi();
        var locks = new QsoUploadLocks();
        var bulkEngine = new LotwSyncEngine(api, storage.Logbook, locks);
        var singleEngine = new LotwSyncEngine(api, storage.Logbook, locks);
        var bulk = bulkEngine.SyncAsync(false, true, false, CancellationToken.None);
        await api.Started.Task.WaitAsync(TimeSpan.FromSeconds(10));
        var single = singleEngine.UploadSingleAsync(qso.Clone(), CancellationToken.None);
        api.Release.TrySetResult();
        await Task.WhenAll(bulk, single).WaitAsync(TimeSpan.FromSeconds(10));

        Assert.Equal(1, api.UploadCount);
    }

    [Fact]
    public async Task BulkUploadDoesNotBlockAnUnrelatedQso()
    {
        var storage = new MemoryStorage();
        var locks = new QsoUploadLocks();
        var first = CreateQso("local-1", "KC7AVA", "N7XAK", ParseUtc("2026-08-08T02:50:00Z"));
        var second = CreateQso("local-2", "KC7AVA", "W1AW", ParseUtc("2026-08-08T02:51:00Z"));
        // Independent uploads need different process locks and different storage guards.
        var logbook = await storage.Logbook.GetLogbookIdentityAsync();
        var firstGuard = UploadGuardStripe.Get(logbook, CreateSyncProvider.Lotw, first.LocalId);
        while (ReferenceEquals(locks.Get(first.LocalId), locks.Get(second.LocalId))
            || UploadGuardStripe.Get(logbook, CreateSyncProvider.Lotw, second.LocalId) == firstGuard)
        {
            second.LocalId += "x";
        }
        await storage.Logbook.InsertQsoAsync(first);
        var api = new BlockingLotwApi();
        var bulkEngine = new LotwSyncEngine(api, storage.Logbook, locks);
        var singleEngine = new LotwSyncEngine(api, storage.Logbook, locks);
        var bulk = bulkEngine.SyncAsync(false, true, false, CancellationToken.None);
        await api.Started.Task.WaitAsync(TimeSpan.FromSeconds(10));
        try
        {
            await storage.Logbook.InsertQsoAsync(second);
            await singleEngine.UploadSingleAsync(second, CancellationToken.None).WaitAsync(TimeSpan.FromSeconds(10));
            Assert.Equal(2, api.UploadCount);
        }
        finally
        {
            api.Release.TrySetResult();
            await bulk.WaitAsync(TimeSpan.FromSeconds(10));
        }
    }

    [Fact]
    public async Task SingleUploadRequiresTheStorageGuardAndCanRetryAfterRelease()
    {
        var storage = new MemoryStorage();
        var qso = CreateQso("local-1", "KC7AVA", "N7XAK", ParseUtc("2026-08-08T02:50:00Z"));
        await storage.Logbook.InsertQsoAsync(qso);
        var api = new FakeLotwApi(new LotwReport([], null));
        var engine = new LotwSyncEngine(api, storage.Logbook);
        using (var guard = await storage.Logbook.TryAcquireUploadGuardAsync(qso.LocalId, CreateSyncProvider.Lotw))
        {
            Assert.NotNull(guard);
            await Assert.ThrowsAsync<InvalidOperationException>(() => engine.UploadSingleAsync(qso, CancellationToken.None));
            Assert.Equal(0, api.UploadCount);
            Assert.Empty(await storage.Logbook.ListUploadClaimsAsync());
        }
        await engine.UploadSingleAsync(qso, CancellationToken.None);
        Assert.Equal(1, api.UploadCount);
    }

    [Theory]
    [InlineData(2)]
    [InlineData(5)]
    public async Task BulkUploadSkipsUnresolvedLotwCreate(int lotwState)
    {
        var storage = new MemoryStorage();
        var qso = CreateQso("local-1", "KC7AVA", "N7XAK", ParseUtc("2026-08-08T02:50:00Z"));
        var identity = await storage.Logbook.GetLogbookIdentityAsync();
        await storage.Logbook.InsertLogQsoOnceAsync(identity, "operation", [1], qso, 1, lotwState);
        var api = new FakeLotwApi(new LotwReport([], null));

        var engine = new LotwSyncEngine(api, storage.Logbook);
        var result = await engine.SyncAsync(false, true, false, CancellationToken.None);

        Assert.Equal(0, result.UploadedRecords);
        Assert.NotNull(result.ErrorSummary);
        Assert.Equal(LotwSyncStatus.LocalOnly, (await storage.Logbook.GetQsoAsync(qso.LocalId))!.LotwSyncStatus);
        await Assert.ThrowsAsync<InvalidOperationException>(() => engine.UploadSingleAsync(qso, CancellationToken.None));
        Assert.Equal(0, api.UploadCount);
        Assert.Equal(LotwSyncStatus.LocalOnly, (await storage.Logbook.GetQsoAsync(qso.LocalId))!.LotwSyncStatus);
        if (lotwState == 2)
        {
            await engine.UploadSingleAsync(qso, CancellationToken.None, createOperationId: "operation");
            Assert.Equal(1, api.UploadCount);
        }
        else
        {
            await Assert.ThrowsAsync<InvalidOperationException>(() => engine.UploadSingleAsync(qso, CancellationToken.None, createOperationId: "operation"));
            Assert.Equal(0, api.UploadCount);
        }
    }

    [Fact]
    public async Task PendingCreateDoesNotReportSuccessWhenLocalLotwStateChanged()
    {
        var storage = new MemoryStorage();
        var qso = CreateQso("local-1", "KC7AVA", "N7XAK", ParseUtc("2026-08-08T02:50:00Z"));
        var identity = await storage.GetLogbookIdentityAsync();
        await storage.InsertLogQsoOnceAsync(identity, "operation", [1], qso, 1, 2);
        qso.LotwSyncStatus = LotwSyncStatus.Uploaded;
        await storage.UpdateQsoAsync(qso);
        var api = new FakeLotwApi(new LotwReport([], null));
        var engine = new LotwSyncEngine(api, storage);
        await Assert.ThrowsAsync<InvalidOperationException>(() =>
            engine.UploadSingleAsync(qso, CancellationToken.None, createOperationId: "operation"));
        Assert.Equal(0, api.UploadCount);
        Assert.Single(await storage.ListUploadClaimsAsync());
    }

    [Fact]
    public async Task AcceptedUploadWithRepeatedStorageConflictsIsNotReportedAsSuccess()
    {
        var storage = new MemoryStorage();
        var qso = CreateQso("local-1", "KC7AVA", "N7XAK", ParseUtc("2026-08-08T02:50:00Z"));
        await storage.Logbook.InsertQsoAsync(qso);
        var proxy = DispatchProxy.Create<ILogbookStore, UploadConflictProxy>();
        ((UploadConflictProxy)proxy).Inner = storage.Logbook;
        var api = new FakeLotwApi(new LotwReport([], null));
        var engine = new LotwSyncEngine(api, proxy);

        await Assert.ThrowsAsync<InvalidOperationException>(() => engine.UploadSingleAsync(qso, CancellationToken.None));

        Assert.Equal(1, api.UploadCount);
        Assert.Equal(LotwSyncStatus.LocalOnly, (await storage.Logbook.GetQsoAsync(qso.LocalId))!.LotwSyncStatus);
    }

    [Fact]
    public void ManagedAdifPreservesFalseAndNonBooleanLotwValues()
    {
        var payload = "<CALL:4>W1AW<QSO_DATE:8>20260808<TIME_ON:6>031000<BAND:3>20M<MODE:3>FT8"
            + "<LOTW_QSL_SENT:1>N<LOTW_QSL_RCVD:1>R<EOR>";

        var qso = Assert.Single(ManagedAdifCodec.ParseAdiQsos(System.Text.Encoding.ASCII.GetBytes(payload)));

        Assert.True(qso.HasLotwSent);
        Assert.False(qso.LotwSent);
        Assert.Equal(QslStatus.No, qso.LotwSentStatus);
        Assert.Equal(QslStatus.Requested, qso.LotwReceivedStatus);
        var exported = System.Text.Encoding.ASCII.GetString(ManagedAdifCodec.SerializeAdiQsos([qso], false));
        Assert.Contains("<LOTW_QSL_SENT:1>N", exported, StringComparison.Ordinal);
        Assert.Contains("<LOTW_QSL_RCVD:1>R", exported, StringComparison.Ordinal);
    }

    [Fact]
    public async Task SyncAsyncUploadsAndAppliesConfirmationWithoutReplacingNotes()
    {
        var storage = new MemoryStorage();
        var local = CreateQso("local-1", "KC7AVA", "N7XAK", ParseUtc("2026-08-08T02:50:00Z"));
        local.Notes = "Keep this operator note.";
        await storage.Logbook.InsertQsoAsync(local);

        var fixture = await File.ReadAllBytesAsync(Path.Combine(AppContext.BaseDirectory, "lotw_confirmations.adi"));
        var confirmation = Assert.Single(ManagedAdifCodec.ParseAdiQsos(fixture));
        var api = new FakeLotwApi(new LotwReport([confirmation], "2026-08-09 12:34:56"));
        var engine = new LotwSyncEngine(api, storage.Logbook);

        var result = await engine.SyncAsync(fullSync: false, upload: true, download: true, CancellationToken.None);

        Assert.Equal(1, result.UploadedRecords);
        Assert.Equal(1, result.ConfirmedRecords);
        Assert.Equal("2026-08-09 12:34:56", result.ConfirmationHighWater);
        var saved = await storage.Logbook.GetQsoAsync("local-1");
        Assert.NotNull(saved);
        Assert.Equal(LotwSyncStatus.Confirmed, saved.LotwSyncStatus);
        Assert.Equal(QslStatus.Yes, saved.LotwSentStatus);
        Assert.Equal(QslStatus.Yes, saved.LotwReceivedStatus);
        Assert.Equal("DM34", saved.WorkedGrid);
        Assert.Equal("Keep this operator note.", saved.Notes);
        var metadata = await storage.Logbook.GetSyncMetadataAsync();
        Assert.Equal("2026-08-09 12:34:56", metadata.LotwLastQsl);
    }

    [Theory]
    [InlineData("W1AW/8", null, false, "FN31", true)]
    [InlineData("W1AW/8", "EN80", false, "EN80", false)]
    [InlineData("W1AW/8", "EN80", true, "EN80", true)]
    [InlineData("W1AW", null, false, "FN31", false)]
    [InlineData("W1AW", "EM79", false, "EM79", false)]
    public async Task ConfirmationKeepsLocalGridAndFlagsOnlyNewPortableGrids(
        string call, string? initial, bool marked, string expected, bool expectedMarker)
    {
        var storage = new MemoryStorage();
        var time = ParseUtc("2026-08-08T02:50:00Z");
        var local = CreateQso("local", "KC7AVA", call, time);
        local.WorkedState = "OH";
        local.WorkedCqZone = 4;
        if (initial is not null)
        {
            local.WorkedGrid = initial;
            local.WorkedGridUnverified = marked;
        }
        await storage.Logbook.InsertQsoAsync(local);
        var confirmation = CreateQso("report", "KC7AVA", call, time);
        confirmation.WorkedGrid = "FN31";
        confirmation.WorkedState = "CT";
        confirmation.WorkedCqZone = 5;
        confirmation.WorkedDxcc = 291;
        var engine = new LotwSyncEngine(new FakeLotwApi(new LotwReport([confirmation], null)), storage.Logbook);

        var result = await engine.SyncAsync(fullSync: false, upload: false, download: true, CancellationToken.None);

        Assert.Equal(1, result.ConfirmedRecords);
        var saved = await storage.Logbook.GetQsoAsync("local");
        Assert.NotNull(saved);
        Assert.Equal(expected, saved.WorkedGrid);
        Assert.Equal(expectedMarker, saved.WorkedGridUnverified);
        Assert.Equal("OH", saved.WorkedState);
        Assert.Equal(4u, saved.WorkedCqZone);
        Assert.Equal(291u, saved.WorkedDxcc);
    }

    [Fact]
    public async Task RepeatedConfirmationWriteConflictsDoNotReportSuccess()
    {
        var storage = new MemoryStorage();
        var local = CreateQso("local", "KC7AVA", "W1AW/8", ParseUtc("2026-08-08T02:50:00Z"));
        await storage.Logbook.InsertQsoAsync(local);
        var proxy = DispatchProxy.Create<ILogbookStore, UploadConflictProxy>();
        ((UploadConflictProxy)proxy).Inner = storage.Logbook;
        var engine = new LotwSyncEngine(new FakeLotwApi(new LotwReport([local], null)), proxy);

        var result = await engine.SyncAsync(fullSync: false, upload: false, download: true, CancellationToken.None);

        Assert.Equal(0, result.ConfirmedRecords);
        Assert.Equal(0, result.UnmatchedRecords);
        Assert.Equal(1, result.ConflictRecords);
        Assert.False((await storage.Logbook.GetQsoAsync("local"))!.LotwReceived);
    }

    [Fact]
    public async Task ConfirmationCannotAttachAHomeGridAfterAPortableCorrection()
    {
        var storage = new MemoryStorage();
        var time = ParseUtc("2026-08-08T02:50:00Z");
        var local = CreateQso("local", "KC7AVA", "N7XAK", time);
        await storage.Logbook.InsertQsoAsync(local);
        var confirmation = CreateQso("report", "KC7AVA", "N7XAK", time);
        confirmation.WorkedGrid = "FN31";
        var edit = local.Clone();
        edit.WorkedCallsign = "N7XAK/8";
        var api = new FakeLotwApi(new LotwReport([confirmation], null), () => storage.Logbook.UpdateQsoAsync(edit));
        var engine = new LotwSyncEngine(api, storage.Logbook);

        var result = await engine.SyncAsync(fullSync: false, upload: false, download: true, CancellationToken.None);

        Assert.Equal(0, result.ConfirmedRecords);
        Assert.Equal(1, result.UnmatchedRecords);
        var saved = await storage.Logbook.GetQsoAsync("local");
        Assert.NotNull(saved);
        Assert.Equal(edit.WorkedCallsign, saved.WorkedCallsign);
        Assert.False(saved.HasWorkedGrid);
        Assert.False(saved.LotwReceived);
    }

    [Fact]
    public async Task SyncAsyncMarksAmbiguousMatchesAsConflict()
    {
        var storage = new MemoryStorage();
        var time = ParseUtc("2026-08-08T02:50:00Z");
        await storage.Logbook.InsertQsoAsync(CreateQso("local-1", "KC7AVA", "N7XAK", time));
        await storage.Logbook.InsertQsoAsync(CreateQso("local-2", "KC7AVA", "N7XAK", time.AddMinutes(2)));
        var report = new LotwReport([CreateQso("report", "KC7AVA", "N7XAK", time.AddMinutes(1))], null);
        var engine = new LotwSyncEngine(new FakeLotwApi(report), storage.Logbook);

        var result = await engine.SyncAsync(fullSync: true, upload: false, download: true, CancellationToken.None);

        Assert.Equal(1, result.ConflictRecords);
        Assert.Equal(LotwSyncStatus.Conflict, (await storage.Logbook.GetQsoAsync("local-1"))!.LotwSyncStatus);
        Assert.Equal(LotwSyncStatus.Conflict, (await storage.Logbook.GetQsoAsync("local-2"))!.LotwSyncStatus);
    }

    [Fact]
    public async Task IncrementalSyncUsesPersistedHighWater()
    {
        var storage = new MemoryStorage();
        await storage.Logbook.UpsertSyncMetadataAsync(new QsoRipper.Engine.Storage.SyncMetadata
        {
            LotwLastQsl = "2026-08-01 00:00:00",
        });
        var api = new FakeLotwApi(new LotwReport([], null));
        var engine = new LotwSyncEngine(api, storage.Logbook);

        await engine.SyncAsync(fullSync: false, upload: false, download: true, CancellationToken.None);

        Assert.Equal("2026-08-01 00:00:00", api.LastSince);
    }

    [Fact]
    public void SharedConfigPersistsLotwSettingsWithoutPasswords()
    {
        var configPath = Path.Combine(Path.GetTempPath(), $"qsoripper-lotw-{Guid.NewGuid():N}.toml");
        try
        {
            var config = SharedPersistedSetupConfig.CreateDefault();
            config.Lotw = new ManagedLotwSettings
            {
                Username = "KC7AVA",
                Password = "website-secret",
                TqslPath = "tqsl",
                StationLocation = "Home",
                CertificatePassword = "certificate-secret",
                TimeoutSeconds = 45,
            };

            SharedSetupConfigPersistence.Save(configPath, config);

            var content = File.ReadAllText(configPath);
            Assert.Contains("[lotw]", content, StringComparison.Ordinal);
            Assert.Contains("station_location = \"Home\"", content, StringComparison.Ordinal);
            Assert.DoesNotContain("website-secret", content, StringComparison.Ordinal);
            Assert.DoesNotContain("certificate-secret", content, StringComparison.Ordinal);
            var loaded = SharedSetupConfigPersistence.Load(configPath).Config.Lotw;
            Assert.NotNull(loaded);
            Assert.Equal("KC7AVA", loaded.Username);
            Assert.Equal((uint)45, loaded.TimeoutSeconds);
        }
        finally
        {
            File.Delete(configPath);
        }
    }

    private static QsoRecord CreateQso(
        string localId,
        string stationCallsign,
        string workedCallsign,
        DateTimeOffset timestamp) => new()
        {
            LocalId = localId,
            StationCallsign = stationCallsign,
            WorkedCallsign = workedCallsign,
            UtcTimestamp = Timestamp.FromDateTimeOffset(timestamp),
            CreatedAt = Timestamp.FromDateTimeOffset(timestamp),
            UpdatedAt = Timestamp.FromDateTimeOffset(timestamp),
            Band = Band._20M,
            Mode = Mode.Ft8,
            LotwSyncStatus = LotwSyncStatus.LocalOnly,
        };

    private static DateTimeOffset ParseUtc(string value) =>
        DateTimeOffset.Parse(value, CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal);

    private sealed class FakeLotwApi(LotwReport report, Func<ValueTask<bool>>? editOnFetch = null) : ILotwApi
    {
        public string? LastSince { get; private set; }
        public int UploadCount { get; private set; }

        public Task<int> UploadQsosAsync(IReadOnlyList<QsoRecord> qsos, CancellationToken cancellationToken)
        {
            UploadCount++;
            return Task.FromResult(qsos.Count);
        }

        public async Task<LotwReport> FetchConfirmationsAsync(string? since, CancellationToken cancellationToken)
        {
            LastSince = since;
            if (editOnFetch is not null)
            {
                await editOnFetch();
            }
            return report;
        }
    }

    private sealed class BlockingLotwApi : ILotwApi
    {
        private int _uploadCount;
        public int UploadCount => _uploadCount;
        public TaskCompletionSource Started { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public TaskCompletionSource Release { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public async Task<int> UploadQsosAsync(IReadOnlyList<QsoRecord> qsos, CancellationToken cancellationToken)
        {
            var count = Interlocked.Increment(ref _uploadCount);
            Started.TrySetResult();
            if (count == 1)
            {
                await Release.Task.WaitAsync(cancellationToken);
            }
            return qsos.Count;
        }

        public Task<LotwReport> FetchConfirmationsAsync(string? since, CancellationToken cancellationToken) =>
            Task.FromResult(new LotwReport([], null));
    }
}

public class UploadConflictProxy : DispatchProxy
{
    public required ILogbookStore Inner { get; set; }

    [SuppressMessage("Reliability", "CA2012:Use ValueTasks correctly", Justification = "The proxy returns the result to the caller.")]
    protected override object? Invoke(MethodInfo? targetMethod, object?[]? args)
    {
        ArgumentNullException.ThrowIfNull(targetMethod);
        if (targetMethod.Name == nameof(ILogbookStore.UpdateQsoIfUnchangedAsync))
        {
            return ValueTask.FromResult(false);
        }
        return targetMethod.Name == nameof(ILogbookStore.CompleteUploadClaimAsync)
            ? ValueTask.FromException(new InvalidOperationException("Simulated storage failure."))
            : targetMethod.Invoke(Inner, args);
    }
}
