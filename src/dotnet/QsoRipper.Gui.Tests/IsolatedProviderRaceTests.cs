using System.Collections.Concurrent;
using System.Diagnostics;
using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Text;
using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

internal sealed class IsolatedProviderRaceFactAttribute : FactAttribute
{
    public IsolatedProviderRaceFactAttribute()
    {
        if (Environment.GetEnvironmentVariable("QSORIPPER_PROVIDER_RACE_TEST") != "1")
        { Skip = "Requires the guarded offline provider-race container."; }
    }
}

public sealed partial class IsolatedProviderRaceTests
{
    [IsolatedProviderRaceFact]
    public async Task RustAndDotnetSerializeConcurrentQrzUploads()
    {
        EnsureOfflineContainer();
        await RaceAsync(firstRust: true);
        await RaceAsync(firstRust: false);
    }

    [IsolatedProviderRaceFact]
    public async Task RustAndDotnetProtectRemoteDeleteDuringSyncAndPurge()
    {
        EnsureOfflineContainer();
        foreach (var firstRust in new[] { true, false })
        {
            foreach (var purge in new[] { false, true })
            { await DeleteRaceAsync(firstRust, purge); }
        }
    }

    [IsolatedProviderRaceFact]
    public async Task DeleteIntentSurvivesAnInFlightCreateOnBothEngines()
    {
        EnsureOfflineContainer();
        await DeleteDuringCreateAsync(firstRust: true);
        await DeleteDuringCreateAsync(firstRust: false);
    }

    private static async Task RaceAsync(bool firstRust)
    {
        var root = Path.Combine("/tmp/qsoripper-test-home", "provider-race-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        var db = Path.Combine(root, "logbook.db");
        var config = Path.Combine(root, "config.toml");
        var fakePort = ReservePort();
        await using var provider = new FakeQrz(fakePort);
        await WriteConfigAsync(config, fakePort);

        var firstPort = ReservePort();
        var secondPort = ReservePort();
        using var firstProcess = StartEngine(firstRust, firstPort, config, db, fakePort, root);
        using var firstChannel = GrpcChannel.ForAddress($"http://127.0.0.1:{firstPort}");
        var first = new LogbookService.LogbookServiceClient(firstChannel);
        await WaitUntilReady(firstChannel, config, db);
        using var secondProcess = StartEngine(!firstRust, secondPort, config, db, fakePort, root);
        using var secondChannel = GrpcChannel.ForAddress($"http://127.0.0.1:{secondPort}");
        var second = new LogbookService.LogbookServiceClient(secondChannel);
        await WaitUntilReady(secondChannel, config, db);

        var identity = (await first.GetLogbookIdentityAsync(new GetLogbookIdentityRequest())).LogbookId;
        Assert.Equal(identity, (await second.GetLogbookIdentityAsync(new GetLogbookIdentityRequest())).LogbookId);
        var request = NewUpload(identity);
        var send = first.LogQsoOnceAsync(request, deadline: DateTime.UtcNow.AddSeconds(30)).ResponseAsync;
        try
        {
            await provider.FirstInsert.Task.WaitAsync(TimeSpan.FromSeconds(15));
            var unresolved = await second.ListUnresolvedUploadsAsync(new ListUnresolvedUploadsRequest { ExpectedLogbookId = identity });
            var item = Assert.Single(unresolved.Uploads);
            Assert.Equal(UnresolvedUploadState.InFlight, item.State);
            var error = await Assert.ThrowsAsync<RpcException>(async () => await second.ResolveUnresolvedUploadAsync(new ResolveUnresolvedUploadRequest
            {
                ExpectedLogbookId = identity,
                LocalId = item.LocalId,
                Provider = RemoteUploadProvider.Qrz,
                ExpectedRevision = item.Revision,
                Action = UploadReconciliationAction.VerifiedNotUploadedAllowRetry,
            }));
            Assert.Equal(StatusCode.FailedPrecondition, error.StatusCode);

            var current = (await second.GetQsoAsync(new GetQsoRequest { LocalId = item.LocalId })).Qso;
            var update = await second.UpdateQsoAsync(new UpdateQsoRequest { Qso = current, SyncToQrz = true }, deadline: DateTime.UtcNow.AddSeconds(5));
            Assert.False(update.SyncSuccess);
            Assert.Equal(1, provider.InsertCount);
        }
        finally
        { provider.Release(); }
        var result = await send.WaitAsync(TimeSpan.FromSeconds(15));
        Assert.Equal(LogQsoOnceSyncState.Succeeded, result.QrzSyncState);
        Assert.Equal(1, provider.InsertCount);
        Assert.Empty((await second.ListUnresolvedUploadsAsync(new ListUnresolvedUploadsRequest { ExpectedLogbookId = identity })).Uploads);
    }

    private static Task WriteConfigAsync(string config, int fakePort) => File.WriteAllTextAsync(config, $"""
            [station_profile]
            profile_name = "Offline test"
            station_callsign = "K7TST"
            operator_callsign = "K7TST"
            grid = "CN87"
            [station_profiles]
            active_profile_id = "offline"
            [[station_profiles.entries]]
            profile_id = "offline"
            profile_name = "Offline test"
            station_callsign = "K7TST"
            operator_callsign = "K7TST"
            grid = "CN87"
            [sync]
            auto_sync_enabled = false
            [qrz_logbook]
            base_url = "http://127.0.0.1:{fakePort}/api"
            """);

    private static LogQsoOnceRequest NewUpload(string identity) => new()
    {
        OperationId = Guid.NewGuid().ToString("D"),
        ExpectedLogbookId = identity,
        SyncToQrz = true,
        Qso = new QsoRecord
        {
            WorkedCallsign = "K8TEST",
            StationCallsign = "K7TST",
            Band = Band._20M,
            Mode = Mode.Cw,
            UtcTimestamp = Timestamp.FromDateTime(DateTime.UnixEpoch.AddDays(20)),
        },
    };

    private static async Task DeleteRaceAsync(bool firstRust, bool purge)
    {
        var root = Path.Combine("/tmp/qsoripper-test-home", "provider-delete-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        var db = Path.Combine(root, "logbook.db");
        var config = Path.Combine(root, "config.toml");
        var fakePort = ReservePort();
        await using var provider = new FakeQrz(fakePort);
        await WriteConfigAsync(config, fakePort);
        var firstPort = ReservePort();
        var secondPort = ReservePort();
        using var firstProcess = StartEngine(firstRust, firstPort, config, db, fakePort, root);
        using var firstChannel = GrpcChannel.ForAddress($"http://127.0.0.1:{firstPort}");
        var first = new LogbookService.LogbookServiceClient(firstChannel);
        await WaitUntilReady(firstChannel, config, db);
        using var secondProcess = StartEngine(!firstRust, secondPort, config, db, fakePort, root);
        using var secondChannel = GrpcChannel.ForAddress($"http://127.0.0.1:{secondPort}");
        var second = new LogbookService.LogbookServiceClient(secondChannel);
        await WaitUntilReady(secondChannel, config, db);

        var identity = (await first.GetLogbookIdentityAsync(new GetLogbookIdentityRequest())).LogbookId;
        Assert.Equal(identity, (await second.GetLogbookIdentityAsync(new GetLogbookIdentityRequest())).LogbookId);
        provider.Release();
        var logged = await first.LogQsoOnceAsync(NewUpload(identity), deadline: DateTime.UtcNow.AddSeconds(15));
        Assert.Equal(LogQsoOnceSyncState.Succeeded, logged.QrzSyncState);
        Assert.True((await first.DeleteQsoAsync(new DeleteQsoRequest { LocalId = logged.LocalId, DeleteFromQrz = true })).RemoteDeleteQueued);
        provider.PauseDeletesAndDropResponse();

        Task operation = purge
            ? first.PurgeDeletedQsosAsync(new PurgeDeletedQsosRequest
            {
                LocalIds = { logged.LocalId },
                IncludePendingRemoteDeletes = true,
                Confirm = true,
            }, deadline: DateTime.UtcNow.AddSeconds(45)).ResponseAsync
            : DrainSyncAsync(first);
        try
        {
            await provider.FirstDelete.Task.WaitAsync(TimeSpan.FromSeconds(20));
            await AssertRestoreBlockedAsync(second, logged.LocalId);
        }
        finally
        { provider.ReleaseDelete(); }
        await operation.WaitAsync(TimeSpan.FromSeconds(45));
        await AssertRestoreBlockedAsync(second, logged.LocalId);

        // Open the same synthetic database in a fresh engine after the response
        // was lost. No test engine is terminated to simulate a crash.
        var reopenedPort = ReservePort();
        using var reopenedProcess = StartEngine(!firstRust, reopenedPort, config, db, fakePort, root);
        using var reopenedChannel = GrpcChannel.ForAddress($"http://127.0.0.1:{reopenedPort}");
        await WaitUntilReady(reopenedChannel, config, db);
        var reopened = new LogbookService.LogbookServiceClient(reopenedChannel);
        await AssertRestoreBlockedAsync(reopened, logged.LocalId);
        provider.AllowDeleteRetry();
        await DrainSyncAsync(reopened);
        Assert.True(provider.DeleteCount >= 2);
        var restored = await second.RestoreQsoAsync(new RestoreQsoRequest { LocalId = logged.LocalId });
        Assert.True(restored.Success);
        Assert.Null(restored.Restored.DeletedAt);
        Assert.False(restored.Restored.PendingRemoteDelete);
        var deletesAfterRestore = provider.DeleteCount;
        await DrainSyncAsync(first);
        await DrainSyncAsync(second);
        Assert.Equal(deletesAfterRestore, provider.DeleteCount);
        Assert.True(provider.DeleteLogids.All(static value => value == "12345"));
    }

    private static async Task DeleteDuringCreateAsync(bool firstRust)
    {
        var root = Path.Combine("/tmp/qsoripper-test-home", "provider-create-delete-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        var db = Path.Combine(root, "logbook.db");
        var config = Path.Combine(root, "config.toml");
        var fakePort = ReservePort();
        await using var provider = new FakeQrz(fakePort);
        await WriteConfigAsync(config, fakePort);
        var firstPort = ReservePort();
        var secondPort = ReservePort();
        using var firstProcess = StartEngine(firstRust, firstPort, config, db, fakePort, root);
        using var firstChannel = GrpcChannel.ForAddress($"http://127.0.0.1:{firstPort}");
        var first = new LogbookService.LogbookServiceClient(firstChannel);
        await WaitUntilReady(firstChannel, config, db);
        using var secondProcess = StartEngine(!firstRust, secondPort, config, db, fakePort, root);
        using var secondChannel = GrpcChannel.ForAddress($"http://127.0.0.1:{secondPort}");
        var second = new LogbookService.LogbookServiceClient(secondChannel);
        await WaitUntilReady(secondChannel, config, db);
        var identity = (await first.GetLogbookIdentityAsync(new GetLogbookIdentityRequest())).LogbookId;
        var send = first.LogQsoOnceAsync(NewUpload(identity), deadline: DateTime.UtcNow.AddSeconds(30)).ResponseAsync;
        string localId;
        try
        {
            await provider.FirstInsert.Task.WaitAsync(TimeSpan.FromSeconds(15));
            var outstanding = await second.ListUnresolvedUploadsAsync(new ListUnresolvedUploadsRequest { ExpectedLogbookId = identity });
            localId = Assert.Single(outstanding.Uploads).LocalId;
            var deleted = await second.DeleteQsoAsync(new DeleteQsoRequest { LocalId = localId, DeleteFromQrz = true });
            Assert.True(deleted.RemoteDeleteQueued);
        }
        finally
        { provider.Release(); }
        var sent = await send.WaitAsync(TimeSpan.FromSeconds(15));
        Assert.Equal(LogQsoOnceSyncState.Succeeded, sent.QrzSyncState);
        var current = (await second.GetQsoAsync(new GetQsoRequest { LocalId = localId })).Qso;
        Assert.NotNull(current.DeletedAt);
        Assert.True(current.PendingRemoteDelete);
        Assert.Equal("12345", current.QrzLogid);
        provider.ReleaseDelete();
        await DrainSyncAsync(second);
        Assert.True(provider.DeleteCount >= 1);
        Assert.True((await first.RestoreQsoAsync(new RestoreQsoRequest { LocalId = localId })).Success);
    }

    private static async Task AssertRestoreBlockedAsync(LogbookService.LogbookServiceClient client, string localId)
    {
        var error = await Assert.ThrowsAsync<RpcException>(async () => await client.RestoreQsoAsync(
            new RestoreQsoRequest { LocalId = localId }, deadline: DateTime.UtcNow.AddSeconds(5)));
        Assert.Equal(StatusCode.FailedPrecondition, error.StatusCode);
    }

    private static async Task DrainSyncAsync(LogbookService.LogbookServiceClient client)
    {
        using var sync = client.SyncWithQrz(new SyncWithQrzRequest(), deadline: DateTime.UtcNow.AddSeconds(45));
        while (await sync.ResponseStream.MoveNext())
        {
            // Consume all progress events until the engine completes the sync.
        }
    }

    private static void EnsureOfflineContainer()
    {
        if (!OperatingSystem.IsLinux() || !File.Exists("/.dockerenv") ||
            Environment.GetEnvironmentVariable("HOME") != "/tmp/qsoripper-test-home" ||
            Environment.GetEnvironmentVariable("DBUS_SESSION_BUS_ADDRESS") != "unix:path=/nonexistent/qsoripper-test-bus" ||
            File.Exists("/run/dbus/system_bus_socket") ||
            !File.ReadLines("/proc/self/mountinfo").Any(static line => line.Contains(" /tmp ", StringComparison.Ordinal) &&
                line.Contains(" - tmpfs ", StringComparison.Ordinal)) ||
            NetworkInterface.GetAllNetworkInterfaces().Any(static i => i.Name != "lo"))
        { throw new InvalidOperationException("Provider race requires the guarded offline container."); }
    }

    private static int ReservePort()
    {
        using var socket = new TcpListener(IPAddress.Loopback, 0);
        socket.Start();
        var port = ((IPEndPoint)socket.LocalEndpoint).Port;
        socket.Stop();
        return port;
    }

    private static OwnedEngine StartEngine(bool rust, int port, string config, string db, int fakePort, string workDir)
    {
        var info = new ProcessStartInfo(rust ? "/workspace/src/rust/target/release/qsoripper-server" : "dotnet")
        {
            WorkingDirectory = workDir,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
        };
        if (!rust)
        { info.ArgumentList.Add("/workspace/src/dotnet/QsoRipper.Engine.DotNet/bin/Release/net10.0/QsoRipper.Engine.DotNet.dll"); }
        foreach (var argument in new[] { "--listen", $"127.0.0.1:{port}", "--config", config })
        { info.ArgumentList.Add(argument); }
        foreach (var key in info.Environment.Keys.Where(static key => key.StartsWith("QSORIPPER_", StringComparison.Ordinal)).ToArray())
        { info.Environment.Remove(key); }
        info.Environment["QSORIPPER_DISABLE_SYSTEM_SECRET_STORE"] = "1";
        info.Environment["QSORIPPER_STORAGE_BACKEND"] = "sqlite";
        info.Environment["QSORIPPER_STORAGE_PATH"] = db;
        info.Environment["QSORIPPER_SQLITE_PATH"] = db;
        info.Environment["QSORIPPER_QRZ_LOGBOOK_API_KEY"] = "SYNTHETIC_TEST_KEY";
        info.Environment["QSORIPPER_QRZ_LOGBOOK_BASE_URL"] = $"http://127.0.0.1:{fakePort}/api";
        var process = Process.Start(info) ?? throw new InvalidOperationException("Cannot start isolated engine.");
        _ = process.StandardOutput.ReadToEndAsync();
        _ = process.StandardError.ReadToEndAsync();
        return new OwnedEngine(process);
    }

    private sealed class OwnedEngine(Process process) : IDisposable
    {
        public void Dispose()
        {
            try
            {
                if (!process.HasExited)
                {
                    process.Kill(entireProcessTree: true);
                    process.WaitForExit();
                }
            }
            finally
            { process.Dispose(); }
        }
    }

    private static async Task WaitUntilReady(GrpcChannel channel, string config, string database)
    {
        var setup = new SetupService.SetupServiceClient(channel);
        var developer = new DeveloperControlService.DeveloperControlServiceClient(channel);
        for (var i = 0; i < 100; i++)
        {
            try
            {
                var status = (await setup.GetSetupStatusAsync(new GetSetupStatusRequest(), deadline: DateTime.UtcNow.AddSeconds(1))).Status;
                var runtime = (await developer.GetRuntimeConfigAsync(new GetRuntimeConfigRequest())).Snapshot;
                Assert.Equal(config, Path.GetFullPath(status.ConfigPath));
                Assert.Equal("K7TST", status.StationProfile.StationCallsign);
                Assert.Equal(database, Path.GetFullPath(runtime.PersistenceLocation));
                Assert.Equal("sqlite", runtime.ActiveStorageBackend, ignoreCase: true);
                return;
            }
            catch (RpcException ex) when (ex.StatusCode is StatusCode.Unavailable or StatusCode.DeadlineExceeded)
            { await Task.Delay(100); }
        }
        throw new TimeoutException("The isolated test engine did not start.");
    }

    private sealed class FakeQrz : IAsyncDisposable
    {
        private readonly HttpListener _listener = new();
        private readonly TaskCompletionSource _release = new(TaskCreationOptions.RunContinuationsAsynchronously);
        private readonly TaskCompletionSource _deleteRelease = new(TaskCreationOptions.RunContinuationsAsynchronously);
        private readonly Task _loop;
        private int _inserts;
        private int _deletes;
        private int _dropDeleteResponses;
        public TaskCompletionSource FirstInsert { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public TaskCompletionSource FirstDelete { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public ConcurrentBag<string> DeleteLogids { get; } = [];
        public int InsertCount => Volatile.Read(ref _inserts);
        public int DeleteCount => Volatile.Read(ref _deletes);

        public FakeQrz(int port)
        {
            _listener.Prefixes.Add($"http://127.0.0.1:{port}/");
            _listener.Start();
            _loop = RunAsync();
        }

        public void Release() => _release.TrySetResult();
        public void PauseDeletesAndDropResponse() => Volatile.Write(ref _dropDeleteResponses, 1);
        public void ReleaseDelete() => _deleteRelease.TrySetResult();
        public void AllowDeleteRetry() => Volatile.Write(ref _dropDeleteResponses, 0);

        private async Task RunAsync()
        {
            while (_listener.IsListening)
            {
                HttpListenerContext context;
                try
                { context = await _listener.GetContextAsync(); }
                catch (HttpListenerException) { break; }
                catch (ObjectDisposedException) { break; }
                _ = RespondAsync(context);
            }
        }

        private async Task RespondAsync(HttpListenerContext context)
        {
            using var reader = new StreamReader(context.Request.InputStream);
            var form = await reader.ReadToEndAsync();
            var insert = form.Split('&').Any(static part => part.Equals("ACTION=INSERT", StringComparison.OrdinalIgnoreCase));
            var delete = form.Split('&').Any(static part => part.Equals("ACTION=DELETE", StringComparison.OrdinalIgnoreCase));
            if (insert)
            {
                Interlocked.Increment(ref _inserts);
                FirstInsert.TrySetResult();
                await _release.Task;
            }
            if (delete)
            {
                Interlocked.Increment(ref _deletes);
                var ids = form.Split('&').FirstOrDefault(static part => part.StartsWith("LOGIDS=", StringComparison.OrdinalIgnoreCase));
                DeleteLogids.Add(ids is null ? "" : Uri.UnescapeDataString(ids[7..]));
                FirstDelete.TrySetResult();
                await _deleteRelease.Task;
                if (Volatile.Read(ref _dropDeleteResponses) != 0)
                {
                    context.Response.Abort();
                    return;
                }
            }
            var bytes = Encoding.UTF8.GetBytes(insert ? "RESULT=OK&LOGID=12345" :
                delete ? "RESULT=OK&COUNT=1" : "RESULT=OK&COUNT=0&CALLSIGN=K7TST");
            context.Response.ContentType = "text/plain";
            context.Response.ContentLength64 = bytes.Length;
            await context.Response.OutputStream.WriteAsync(bytes);
            context.Response.Close();
        }

        public async ValueTask DisposeAsync()
        {
            Release();
            ReleaseDelete();
            _listener.Close();
            await _loop;
        }
    }
}
