using System.Diagnostics.CodeAnalysis;
using System.Globalization;
using System.Reflection;
using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;
using QsoRipper.Engine.DotNet.Lotw;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;
using QsoRipper.Engine.Storage.Sqlite;
using QsoRipper.Services;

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
        var confirmation = Confirmation(call, time);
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
        var engine = new LotwSyncEngine(new FakeLotwApi(new LotwReport([Confirmation(local.WorkedCallsign, local.UtcTimestamp.ToDateTimeOffset())], null)), proxy);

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
        var confirmation = Confirmation("N7XAK", time);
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
        var report = new LotwReport([Confirmation("N7XAK", time.AddMinutes(1))], null);
        var engine = new LotwSyncEngine(new FakeLotwApi(report), storage.Logbook);

        var result = await engine.SyncAsync(fullSync: true, upload: false, download: true, CancellationToken.None);

        Assert.Equal(1, result.ConflictRecords);
        Assert.Equal(LotwSyncStatus.Conflict, (await storage.Logbook.GetQsoAsync("local-1"))!.LotwSyncStatus);
        Assert.Equal(LotwSyncStatus.Conflict, (await storage.Logbook.GetQsoAsync("local-2"))!.LotwSyncStatus);
    }

    [Fact]
    public void PhaseSpecificConfigurationProtectsCredentials()
    {
        using var upload = new LotwClient(new ManagedLotwSettings { TqslPath = "tqsl", StationLocation = "Home" },
            null, upload: true, download: false);
        var settings = new ManagedLotwSettings { Username = "W1AW", Password = Guid.NewGuid().ToString() };
        using var download = new LotwClient(settings, null, upload: false, download: true);
        foreach (var url in new[] { "http://example.org/report", "file:///report", "https://user@example.org/report" })
        {
            settings.ReportUrl = url;
            Assert.Throws<LotwConfigurationException>(() => new LotwClient(settings, null, upload: false, download: true));
        }
        settings.ReportUrl = "http://[::1]/report";
        using var loopback = new LotwClient(settings, null, upload: false, download: true);
    }

    [Fact]
    public async Task InitialAndFullDownloadsStartBeforeAnyLotwConfirmations()
    {
        var store = new MemoryStorage();
        var api = new FakeLotwApi(new LotwReport([], "2026-08-09 12:34:56"));
        var engine = new LotwSyncEngine(api, store);
        foreach (var full in new[] { false, true })
        {
            await engine.SyncAsync(full, false, true, CancellationToken.None);
            Assert.Equal("1970-01-01", api.LastSince);
        }
    }

    [Fact]
    public async Task ParsesStandardAndLegacyReportFieldsWithoutInferringStationFromOperator()
    {
        var text = await File.ReadAllTextAsync(Path.Combine(AppContext.BaseDirectory, "lotw_confirmations.adi"));
        var legacy = LotwReport.Parse(text);
        Assert.Throws<InvalidOperationException>(() => LotwReport.Parse(text.Replace("20260809", "20260231", StringComparison.Ordinal)));
        Assert.Throws<InvalidOperationException>(() => LotwReport.Parse(text.Replace("<EOR>", "<QSL_RCVD:1>X<EOR>", StringComparison.Ordinal)));
        Assert.Equal("2026-08-09 12:34:56", legacy.HighWater);
        Assert.True(Assert.Single(legacy.Confirmations).LotwReceived);
        var standard = text.Replace("LOTW_QSL", "QSL", StringComparison.Ordinal)
            .Replace("<MODE:3>", "<APP_LoTW_MODE:3>", StringComparison.Ordinal)
            .Replace("<STATION_CALLSIGN:6>KC7AVA", "<OPERATOR:4>W1AW<APP_LoTW_OWNCALL:6>KC7AVA", StringComparison.Ordinal);
        var qso = Assert.Single(LotwReport.Parse(standard).Confirmations);
        Assert.Equal(Mode.Ft8, qso.Mode);
        Assert.Equal(QslStatus.Yes, qso.QslReceivedStatus);
        Assert.Equal("KC7AVA", qso.ExtraFields["APP_LOTW_OWNCALL"]);
        Assert.Empty(qso.StationCallsign);
        Assert.Empty(LotwReport.Parse("<APP_LOTW_NUMREC:1>0<EOH>").Confirmations);
    }

    [Theory]
    [InlineData("Service unavailable")]
    [InlineData("<APP_LOTW_NUMREC:1>1<EOH>")]
    [InlineData("<APP_LOTW_NUMREC:1>0<EOH><CALL:4>W1AW")]
    [InlineData("<APP_LOTW_NUMREC:1>0<EOH><CALL:4>W1AW<EOR>")]
    [InlineData("<APP_LOTW_NUMREC:1>z<EOH>")]
    [InlineData("<APP_LOTW_LASTQSL:19>2026-02-31 21:00:00<APP_LOTW_NUMREC:1>0<EOH>")]
    [InlineData("<APP_LOTW_NUMREC:1>0<EOH><EOH>")]
    [InlineData("<APP_LOTW_NUMREC:1>1<EOH><QSL_RCVD:1>Y<QSL_RCVD:1>N<EOR>")]
    public void RejectsIncompleteOrMalformedReports(string text)
    {
        var error = Assert.Throws<InvalidOperationException>(() => LotwReport.Parse(text));
        Assert.DoesNotContain(text, error.Message, StringComparison.Ordinal);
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

    [Fact]
    public async Task NotesDoNotTriggerAnotherUploadButFrequencyChangesDo()
    {
        foreach (var status in new[] { LotwSyncStatus.Uploaded, LotwSyncStatus.Confirmed })
        {
            var store = new MemoryStorage();
            var api = new FakeLotwApi(new LotwReport([], null));
            var path = Path.Combine(Path.GetTempPath(), $"lotw-{Guid.NewGuid():N}", "config.toml");
            var state = new ManagedEngineState(path, store, null, null, null, null, null, null, null, lotwApi: api);
            var local = CreateQso("local", "KC7AVA", "W1AW", ParseUtc("2026-08-08T02:50:00Z"));
            local.LotwSyncStatus = status;
            local.LotwSent = true;
            local.LotwSentStatus = QslStatus.Yes;
            await store.InsertQsoAsync(local);
            var edited = local.Clone();
            edited.Notes = "Local notes";
            edited.Comment = "A new comment";
            var merged = state.MergeQsoUpdate(new MergeQsoUpdateRequest { BaseQso = local, Qso = edited });
            Assert.Equal(status, merged.Qso.LotwSyncStatus);
            var request = new SyncWithLotwRequest { Upload = true, Download = false };
            var unchanged = state.SyncWithLotw(request, CancellationToken.None);
            Assert.Equal(0U, unchanged.UploadedRecords);
            Assert.False(unchanged.HasError);
            Assert.False(unchanged.HasConfirmationHighWater);
            edited.FrequencyHz = 14_074_000;
            Assert.True(state.UpdateQso(new UpdateQsoRequest { Qso = edited }).Success);
            Assert.Equal(LotwSyncStatus.Modified, state.GetQso("local")!.LotwSyncStatus);
            Assert.Equal(1U, state.SyncWithLotw(request, CancellationToken.None).UploadedRecords);
        }
    }

    [Fact]
    public async Task IndependentSaveCompletesWhileEachPerOperationLotwUploadWaits()
    {
        foreach (var method in new[] { "log", "once", "update", "merge" })
        {
            var store = new MemoryStorage();
            var api = new BlockingLotwApi();
            var path = Path.Combine(Path.GetTempPath(), $"lotw-{Guid.NewGuid():N}", "config.toml");
            var state = new ManagedEngineState(path, store, null, null, null, null, null, null, null, lotwApi: api);
            state.SetSessionStationProfileOverride(new StationProfile { StationCallsign = "KC7AVA", ProfileName = "Test" });
            var time = ParseUtc("2026-08-08T02:50:00Z");
            var original = CreateQso("test", "KC7AVA", "W1AW", time);
            var identity = state.GetLogbookIdentity().LogbookId;
            if (method is "update" or "merge")
            {
                await store.InsertQsoAsync(original);
            }
            var edited = original.Clone();
            edited.WorkedCallsign = "N7XAK";
            var pending = Task.Run(() => method switch
            {
                "log" => state.LogQso(new LogQsoRequest { Qso = edited, SyncToLotw = true }).LotwSyncSuccess,
                "once" => state.LogQsoOnce(new LogQsoOnceRequest
                {
                    OperationId = Guid.NewGuid().ToString(),
                    ExpectedLogbookId = identity,
                    Qso = edited,
                    SyncToLotw = true,
                }).LotwSyncState == LogQsoOnceSyncState.Succeeded,
                "update" => state.UpdateQso(new UpdateQsoRequest { Qso = edited, SyncToLotw = true }).LotwSyncSuccess,
                _ => state.MergeQsoUpdate(new MergeQsoUpdateRequest
                {
                    BaseQso = original,
                    Qso = edited,
                    SyncToLotw = true,
                }).LotwSyncSuccess,
            });
            try
            {
                await api.Started.Task.WaitAsync(TimeSpan.FromSeconds(10));
                var saved = await Task.Run(() => state.LogQsoOnce(new LogQsoOnceRequest
                {
                    OperationId = Guid.NewGuid().ToString(),
                    ExpectedLogbookId = identity,
                    Qso = CreateQso("second", "KC7AVA", "N0CALL", time),
                })).WaitAsync(TimeSpan.FromSeconds(5));
                Assert.Equal("N0CALL", (await store.GetQsoAsync(saved.LocalId))!.WorkedCallsign);
                Assert.False(pending.IsCompleted);
            }
            finally
            {
                api.Release.TrySetResult();
                Assert.True(await pending.WaitAsync(TimeSpan.FromSeconds(10)));
            }
        }
    }

    [Fact]
    public void LotwRefreshCanExcludeAQueuedContactAndAStaleFileCannotRequeueIt()
    {
        var store = new MemoryStorage();
        var api = new FakeLotwApi(new LotwReport([], null));
        var path = Path.Combine(Path.GetTempPath(), $"lotw-{Guid.NewGuid():N}", "config.toml");
        var state = new ManagedEngineState(path, store, null, null, null, null, null, null, null, lotwApi: api);
        static byte[] Adif(string status) => System.Text.Encoding.UTF8.GetBytes(
            $"<STATION_CALLSIGN:6>KC7AVA<CALL:4>W1AW<QSO_DATE:8>20260203<TIME_ON:6>120000<BAND:3>20M<MODE:2>CW<LOTW_QSL_SENT:1>{status}<EOR>");
        Assert.Equal(1U, state.ImportAdif(Adif("Q"), refresh: false).RecordsImported);
        Assert.Equal(1U, state.ImportAdif(Adif("N"), refresh: true).RecordsUpdated);
        Assert.Equal(0U, state.ImportAdif(Adif("Q"), refresh: true).RecordsUpdated);
        Assert.Equal(QslStatus.No, Assert.Single(state.ListQsos(new ListQsosRequest())).LotwSentStatus);
        var request = new SyncWithLotwRequest { Upload = true, Download = false };
        Assert.Equal(0U, state.SyncWithLotw(request, CancellationToken.None).UploadedRecords);
        Assert.Empty(api.Uploaded);
    }

    [Fact]
    public async Task LotwAndQrzPreserveEachOthersProgressWhenBothStartFromTheSameSnapshot()
    {
        foreach (var sqlite in new[] { false, true })
        {
            IEngineStorage storage = sqlite ? new SqliteStorageBuilder().InMemory().Build() : new MemoryStorage();
            try
            {
                var store = storage.Logbook;
                var start = await store.GetSyncMetadataAsync();
                var time = ParseUtc("2026-08-08T02:50:00Z");
                var qrz = start with { QrzQsoCount = 7, QrzLogbookOwner = "W1AW", LastSync = time };
                var lotw = start with { LotwLastQsl = "2026-08-09 12:34:56", LotwLastSync = time.AddDays(1) };
                await store.UpdateProviderMetadataAsync(CreateSyncProvider.Qrz, qrz);
                await store.UpdateProviderMetadataAsync(CreateSyncProvider.Lotw, lotw);
                var both = qrz with { LotwLastQsl = lotw.LotwLastQsl, LotwLastSync = lotw.LotwLastSync };
                Assert.Equal(both, await store.GetSyncMetadataAsync());
                await store.UpdateProviderMetadataAsync(CreateSyncProvider.Qrz, qrz with { QrzQsoCount = 9 });
                Assert.Equal(both with { QrzQsoCount = 9 }, await store.GetSyncMetadataAsync());
            }
            finally
            {
                (storage as IDisposable)?.Dispose();
            }
        }
    }

    [Fact]
    public async Task MissingSignerReleasesOnlyTheAttemptedStationForRetry()
    {
        foreach (var sqlite in new[] { false, true })
        {
            IEngineStorage storage = sqlite ? new SqliteStorageBuilder().InMemory().Build() : new MemoryStorage();
            try
            {
                var store = storage.Logbook;
                var time = ParseUtc("2026-08-08T02:50:00Z");
                var home = CreateQso("home", "KC7AVA", "N7XAK", time);
                home.StationSnapshot = new StationSnapshot { StationCallsign = "KC7AVA", Grid = "CN87ab" };
                var away = CreateQso("away", "KC7AVA", "N7XAK", time);
                away.StationSnapshot = new StationSnapshot { StationCallsign = "KC7AVA", Grid = "DM34" };
                var other = CreateQso("other", "K7TST", "N7XAK", time);
                foreach (var qso in new[] { home, away, other })
                {
                    await store.InsertQsoAsync(qso);
                }
                using var client = new LotwClient(new ManagedLotwSettings
                {
                    Username = "K7TST",
                    Password = Guid.NewGuid().ToString(),
                    TqslPath = Path.Combine(Path.GetTempPath(), Guid.NewGuid().ToString(), "missing"),
                    StationLocation = "Test station",
                }, new StationProfile { StationCallsign = "kc7ava", Grid = "CN87" });
                var result = await new LotwSyncEngine(client, store).SyncAsync(false, true, false, CancellationToken.None);
                Assert.Equal(0, result.UploadedRecords);
                Assert.Equal(3, result.ErrorRecords);
                Assert.Empty(await store.ListUploadClaimsAsync());
                Assert.Equal(LotwSyncStatus.Failed, (await store.GetQsoAsync("home"))!.LotwSyncStatus);
                Assert.Equal(away, await store.GetQsoAsync("away"));
                Assert.Equal(other, await store.GetQsoAsync("other"));
                var api = new FakeLotwApi(new LotwReport([], null));
                await new LotwSyncEngine(api, store).UploadSingleAsync(home, CancellationToken.None);
                Assert.Equal(LotwSyncStatus.Uploaded, (await store.GetQsoAsync("home"))!.LotwSyncStatus);
            }
            finally
            {
                (storage as IDisposable)?.Dispose();
            }
        }
    }

    [Fact]
    public async Task ExclusionsApplyToBatchesSingleUploadsAndClaims()
    {
        var store = new MemoryStorage();
        var api = new FakeLotwApi(new LotwReport([], null));
        var engine = new LotwSyncEngine(api, store);
        var time = ParseUtc("2026-08-08T02:50:00Z");
        foreach (var (id, status, sent) in new (string, QslStatus, bool?)[]
        {
            ("no", QslStatus.No, false),
            ("ignore", QslStatus.Ignore, null),
            ("legacy", QslStatus.Unspecified, false),
            ("queued", QslStatus.Queued, null),
            ("requested", QslStatus.Requested, null),
            ("absent", QslStatus.Unspecified, null),
        })
        {
            var local = CreateQso(id, "KC7AVA", "N7XAK", time);
            local.LotwSentStatus = status;
            if (sent.HasValue)
            {
                local.LotwSent = sent.Value;
            }
            await store.InsertQsoAsync(local);
        }
        var result = await engine.SyncAsync(false, true, false, CancellationToken.None);
        Assert.Equal(3, result.UploadedRecords);
        Assert.Equal(0, result.ErrorRecords);
        foreach (var id in new[] { "no", "ignore", "legacy" })
        {
            var stale = CreateQso(id, "KC7AVA", "N7XAK", time);
            await Assert.ThrowsAsync<InvalidOperationException>(() => engine.UploadSingleAsync(stale, CancellationToken.None));
            Assert.Null(await store.BeginUploadClaimAsync(stale, CreateSyncProvider.Lotw, null));
            var saved = await store.GetQsoAsync(id);
            Assert.Equal(LotwSyncStatus.LocalOnly, saved!.LotwSyncStatus);
            Assert.Null(saved.LotwSentDate);
        }
        Assert.Equal(["absent", "queued", "requested"], api.Uploaded.Order(StringComparer.Ordinal));
        Assert.Empty(await store.ListUploadClaimsAsync());
    }

    [Theory]
    [InlineData(QslStatus.No, QslStatus.Unspecified, null)]
    [InlineData(QslStatus.Unspecified, QslStatus.Unspecified, null)]
    [InlineData(QslStatus.Yes, QslStatus.No, false)]
    [InlineData(QslStatus.Ignore, QslStatus.Yes, true)]
    public async Task NegativeMissingOrContradictoryStatusInvalidatesTheWholeReport(
        QslStatus card, QslStatus lotw, bool? received)
    {
        var store = new MemoryStorage();
        var time = ParseUtc("2026-08-08T02:50:00Z");
        var local = CreateQso("local", "KC7AVA", "N7XAK", time);
        await store.InsertQsoAsync(local);
        var remote = local.Clone();
        remote.QslReceivedStatus = card;
        remote.LotwReceivedStatus = lotw;
        if (received.HasValue)
        {
            remote.LotwReceived = received.Value;
        }
        var api = new FakeLotwApi(new LotwReport([Confirmation("N7XAK", time), remote], "2026-08-09 14:00:00"));
        var result = await new LotwSyncEngine(api, store).SyncAsync(false, false, true, CancellationToken.None);
        Assert.Equal(0, result.ConfirmedRecords);
        Assert.Equal(1, result.ErrorRecords);
        Assert.Equal(local, await store.GetQsoAsync("local"));
        Assert.Null((await store.GetSyncMetadataAsync()).LotwLastQsl);
    }

    [Fact]
    public async Task MatchesOnlyTheStationAndExactModeWithALegacyStationFallback()
    {
        var store = new MemoryStorage();
        var time = ParseUtc("2026-08-08T02:50:00Z");
        var local = CreateQso("local", "KC7AVA", "N7XAK", time);
        local.OwnerCallsign = "W1AW";
        local.Submode = "FT8";
        await store.InsertQsoAsync(local);
        var wrong = Confirmation("N7XAK", time);
        wrong.StationCallsign = "W1AW";
        wrong.ExtraFields["APP_LOTW_OWNCALL"] = "KC7AVA";
        wrong.WorkedGrid = "CN87";
        var legacy = Confirmation("N7XAK", time);
        legacy.WorkedCallsign = "n7xak";
        legacy.StationCallsign = string.Empty;
        legacy.ExtraFields["APP_LOTW_OWNCALL"] = "kc7ava";
        var wrongMode = legacy.Clone();
        wrongMode.Mode = Mode.Cw;
        var wrongSubmode = legacy.Clone();
        wrongSubmode.Submode = "FT4";
        var outside = legacy.Clone();
        outside.UtcTimestamp.Seconds += 1800;
        outside.UtcTimestamp.Nanos = 1;
        legacy.UtcTimestamp.Seconds -= 1800;
        var api = new FakeLotwApi(new LotwReport([wrong, wrongMode, wrongSubmode, outside, legacy], null));
        var result = await new LotwSyncEngine(api, store).SyncAsync(false, false, true, CancellationToken.None);
        Assert.Equal(1, result.ConfirmedRecords);
        Assert.Equal(4, result.UnmatchedRecords);
        var saved = await store.GetQsoAsync("local");
        Assert.True(saved!.LotwReceived);
        Assert.Null(saved.LotwReceivedDate);
        Assert.False(saved.HasWorkedGrid);
    }

    private static QsoRecord Confirmation(string call, DateTimeOffset time)
    {
        var report = CreateQso("report", "KC7AVA", call, time);
        report.QslReceivedStatus = QslStatus.Yes;
        return report;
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

    [Fact]
    public async Task PartialBatchAcknowledgmentLeavesEveryAttemptForReview()
    {
        var store = new MemoryStorage();
        var time = ParseUtc("2026-08-08T02:50:00Z");
        await store.InsertQsoAsync(CreateQso("one", "KC7AVA", "N7XAK", time));
        await store.InsertQsoAsync(CreateQso("two", "KC7AVA", "W1AW", time));
        var api = new FakeLotwApi(new LotwReport([], null), acknowledged: 1);
        var result = await new LotwSyncEngine(api, store).SyncAsync(false, true, false, CancellationToken.None);
        Assert.Equal(0, result.UploadedRecords);
        Assert.Equal(2, result.ErrorRecords);
        Assert.Equal(2, (await store.ListUploadClaimsAsync()).Count);
    }

    private sealed class FakeLotwApi(LotwReport report, Func<ValueTask<bool>>? editOnFetch = null, int? acknowledged = null) : ILotwApi
    {
        public List<string> Uploaded { get; } = [];
        public string? LastSince { get; private set; }
        public int UploadCount { get; private set; }

        public Task<int> UploadQsosAsync(IReadOnlyList<QsoRecord> qsos, CancellationToken cancellationToken)
        {
            UploadCount++;
            Uploaded.AddRange(qsos.Select(qso => qso.LocalId));
            return Task.FromResult(acknowledged ?? qsos.Count);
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
