using System.Buffers.Binary;
using System.Net;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using Grpc.Net.Client;
using Microsoft.Data.Sqlite;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

public sealed class IsolatedReconciliationConformanceTests
{
    [IsolatedMergeFact]
    public async Task UploadClaimsAndPortableGridsSurviveEngineSwitch()
    {
        var root = Path.GetFullPath(Required("QSORIPPER_MERGE_TEST_ROOT"));
        var config = Path.GetFullPath(Required("QSORIPPER_MERGE_TEST_CONFIG"));
        var statePath = Path.GetFullPath(Required("QSORIPPER_ONCE_TEST_STATE")) + ".reconciliation.json";
        var phase = Required("QSORIPPER_ONCE_TEST_PHASE");
        var endpoint = new Uri(Required("QSORIPPER_MERGE_TEST_ENDPOINT"));
        Assert.True(IPAddress.TryParse(endpoint.Host, out var address) && IPAddress.IsLoopback(address));
        Assert.True(IsWithin(root, config));
        Assert.True(IsWithin(root, statePath));
        Assert.True(File.Exists(Path.Combine(root, ".merge-conformance-fixture")));
        Assert.Equal("sqlite", Required("QSORIPPER_MERGE_TEST_STORAGE"));

        using var channel = GrpcChannel.ForAddress(endpoint);
        var setup = (await new SetupService.SetupServiceClient(channel).GetSetupStatusAsync(new GetSetupStatusRequest())).Status;
        var runtime = (await new DeveloperControlService.DeveloperControlServiceClient(channel).GetRuntimeConfigAsync(new GetRuntimeConfigRequest())).Snapshot;
        var database = Path.GetFullPath(runtime.PersistenceLocation);
        Assert.Equal(config, Path.GetFullPath(setup.ConfigPath));
        Assert.Equal("K7TST", setup.StationProfile.StationCallsign);
        Assert.Equal("sqlite", runtime.ActiveStorageBackend, ignoreCase: true);
        Assert.True(IsWithin(Path.GetDirectoryName(config)!, database));
        Assert.True(File.Exists(database));

        var client = new LogbookService.LogbookServiceClient(channel);
        var identity = (await client.GetLogbookIdentityAsync(new GetLogbookIdentityRequest())).LogbookId;
        Assert.True(Guid.TryParse(identity, out var parsed) && parsed != Guid.Empty);
        Assert.Equal(0x3e, Stripe("00000000-0000-0000-0000-000000000001", RemoteUploadProvider.Qrz, "K7AA"));

        if (phase == "seed")
        {
            var (qrz, seedQrzRequest) = await CreateOnce(client, identity, "K4SYNC");
            var (retry, seedRetryRequest) = await CreateOnce(client, identity, "K5SYNC");
            var lotw = await Create(client, "K6SYNC");
            var seedCombined = await Create(client, "K7SYNC");
            var portable = await ImportPortable(client);
            var external = await SeedExternalContact(client);
            var state = new FixtureState(identity, qrz.LocalId, retry.LocalId, lotw.LocalId, seedCombined.LocalId, portable.LocalId, external.LocalId,
                seedQrzRequest.OperationId, seedRetryRequest.OperationId, Guid.NewGuid().ToString("D"),
                Guid.NewGuid().ToString("D"), Guid.NewGuid().ToString("D"),
                Convert.ToBase64String(seedQrzRequest.ToByteArray()), Convert.ToBase64String(seedRetryRequest.ToByteArray()));
            // These rows model a sender that stopped after recording an upload attempt.
            // No remote provider is contacted by this fixture.
            await InsertClaim(database, qrz, 1, state.QrzRevision, createState: 5);
            await InsertClaim(database, retry, 1, state.RetryRevision, createState: 2);
            await InsertClaim(database, lotw, 2, state.LotwRevision);
            await InsertClaim(database, seedCombined, 1, state.CombinedQrzRevision);
            await InsertClaim(database, seedCombined, 2, state.CombinedLotwRevision);
            await CheckClaim(client, database, state.Identity, qrz.LocalId, RemoteUploadProvider.Qrz, state.QrzRevision);
            await File.WriteAllTextAsync(statePath, JsonSerializer.Serialize(state));
            return;
        }

        Assert.Equal("replay", phase);
        var saved = JsonSerializer.Deserialize<FixtureState>(await File.ReadAllTextAsync(statePath));
        Assert.NotNull(saved);
        Assert.Equal(identity, saved.Identity);
        await CheckExternalReplay(client, saved.ExternalId);
        var qrzRequest = LogQsoOnceRequest.Parser.ParseFrom(Convert.FromBase64String(saved.QrzRequest));
        var retryRequest = LogQsoOnceRequest.Parser.ParseFrom(Convert.FromBase64String(saved.RetryRequest));
        Assert.Equal(LogQsoOnceSyncState.Unknown, (await client.LogQsoOnceAsync(qrzRequest)).QrzSyncState);
        Assert.Equal(LogQsoOnceSyncState.Unknown, (await client.LogQsoOnceAsync(retryRequest)).QrzSyncState);
        await CheckClaim(client, database, identity, saved.QrzId, RemoteUploadProvider.Qrz, saved.QrzRevision);
        var all = await List(client, identity);
        Assert.Contains(all, item => item.LocalId == saved.RetryId && item.Revision == saved.RetryRevision && item.State == UnresolvedUploadState.Unknown);
        Assert.Contains(all, item => item.LocalId == saved.LotwId && item.Revision == saved.LotwRevision && item.State == UnresolvedUploadState.Unknown);

        var portableQso = await Get(client, saved.PortableId);
        AssertPortableReferences(portableQso);
        Assert.Equal(portableQso, await ImportPortable(client, replay: true));
        Assert.Equal("FN31", portableQso.WorkedGrid);
        Assert.Equal(Band._20M, portableQso.Band);
        Assert.Equal(7_100_123ul, portableQso.FrequencyHz);
        Assert.True(portableQso.WorkedGridUnverified);
        portableQso.WorkedGridUnverified = false; // Simulate a legacy client that does not know this field.
        portableQso.Comment = "Legacy client edit";
        await client.UpdateQsoAsync(new UpdateQsoRequest { Qso = portableQso });
        portableQso = await Get(client, saved.PortableId);
        Assert.True(portableQso.WorkedGridUnverified);
        Assert.Equal(Band._20M, portableQso.Band);
        Assert.Equal(7_100_123ul, portableQso.FrequencyHz);
        portableQso.WorkedGrid = "CN87";
        await client.UpdateQsoAsync(new UpdateQsoRequest { Qso = portableQso });
        var corrected = await Get(client, saved.PortableId);
        Assert.Equal("CN87", corrected.WorkedGrid);
        Assert.False(corrected.WorkedGridUnverified);
        AssertPortableReferences(corrected);

        var originalQrz = await Get(client, saved.QrzId);
        var changedQrz = originalQrz.Clone();
        changedQrz.Comment = "Newer local edit";
        // Simulate another writer with a timestamp equal to the upload snapshot.
        await ReplaceFixtureRecord(database, changedQrz);
        Assert.Equal(originalQrz.UpdatedAt, (await Get(client, saved.QrzId)).UpdatedAt);
        var unresolvedQrz = Assert.Single(await List(client, identity), item => item.LocalId == saved.QrzId);
        Assert.Equal(originalQrz.Comment, unresolvedQrz.AttemptedQso.Comment);
        await AssertResolveFails(client, identity, saved.QrzId, RemoteUploadProvider.Qrz, Guid.NewGuid().ToString("D"), UploadReconciliationAction.AlreadyUploaded, "12345");
        await AssertResolveFails(client, Guid.NewGuid().ToString("D"), saved.QrzId, RemoteUploadProvider.Qrz, saved.QrzRevision, UploadReconciliationAction.AlreadyUploaded, "12345");
        await Resolve(client, identity, saved.QrzId, RemoteUploadProvider.Qrz, saved.QrzRevision, UploadReconciliationAction.AlreadyUploaded, "12345");
        var resolvedQrz = await Get(client, saved.QrzId);
        Assert.Equal("Newer local edit", resolvedQrz.Comment);
        Assert.Equal("12345", resolvedQrz.QrzLogid);
        Assert.Equal(SyncStatus.Modified, resolvedQrz.SyncStatus);
        Assert.Equal(LogQsoOnceSyncState.Succeeded, (await client.LogQsoOnceAsync(qrzRequest)).QrzSyncState);

        await Resolve(client, identity, saved.RetryId, RemoteUploadProvider.Qrz, saved.RetryRevision, UploadReconciliationAction.VerifiedNotUploadedAllowRetry);
        var retryQso = await Get(client, saved.RetryId);
        Assert.True(string.IsNullOrEmpty(retryQso.QrzLogid));
        Assert.NotEqual(SyncStatus.Synced, retryQso.SyncStatus);
        Assert.Equal(LogQsoOnceSyncState.Failed, (await client.LogQsoOnceAsync(retryRequest)).QrzSyncState);
        await AssertResolveFails(client, identity, saved.RetryId, RemoteUploadProvider.Qrz, saved.RetryRevision, UploadReconciliationAction.VerifiedNotUploadedAllowRetry);

        var changedLotw = await Get(client, saved.LotwId);
        changedLotw.Comment = "Newer LoTW edit";
        await client.UpdateQsoAsync(new UpdateQsoRequest { Qso = changedLotw });
        await Resolve(client, identity, saved.LotwId, RemoteUploadProvider.Lotw, saved.LotwRevision, UploadReconciliationAction.AlreadyUploaded);
        var resolvedLotw = await Get(client, saved.LotwId);
        Assert.Equal("Newer LoTW edit", resolvedLotw.Comment);
        Assert.True(resolvedLotw.LotwSent);
        Assert.Equal(LotwSyncStatus.Modified, resolvedLotw.LotwSyncStatus);

        Task ResolveQrz() => Resolve(client, identity, saved.CombinedId, RemoteUploadProvider.Qrz, saved.CombinedQrzRevision, UploadReconciliationAction.AlreadyUploaded, "54321");
        Task ResolveLotw() => Resolve(client, identity, saved.CombinedId, RemoteUploadProvider.Lotw, saved.CombinedLotwRevision, UploadReconciliationAction.AlreadyUploaded);
        // The providers can share a SQLite guard. Only independent guards allow concurrent writes.
        if (Stripe(identity, RemoteUploadProvider.Qrz, saved.CombinedId) == Stripe(identity, RemoteUploadProvider.Lotw, saved.CombinedId))
        {
            await ResolveQrz();
            await ResolveLotw();
        }
        else
        {
            await Task.WhenAll(ResolveQrz(), ResolveLotw());
        }
        var combined = await Get(client, saved.CombinedId);
        Assert.Equal("54321", combined.QrzLogid);
        Assert.Equal(SyncStatus.Synced, combined.SyncStatus);
        Assert.True(combined.LotwSent);
        Assert.Equal(LotwSyncStatus.Uploaded, combined.LotwSyncStatus);
        Assert.DoesNotContain(await List(client, identity), item => item.LocalId == saved.QrzId || item.LocalId == saved.RetryId || item.LocalId == saved.LotwId || item.LocalId == saved.CombinedId);
    }

    private static async Task CheckClaim(LogbookService.LogbookServiceClient client, string database, string identity, string localId, RemoteUploadProvider provider, string revision)
    {
        var unknown = Assert.Single(await List(client, identity), item => item.LocalId == localId && item.Provider == provider);
        Assert.Equal(revision, unknown.Revision);
        Assert.Equal(localId, unknown.AttemptedQso.LocalId);
        Assert.Equal(UnresolvedUploadState.Unknown, unknown.State);
        var lockDirectory = database + ".qsoripper-upload-locks";
        Directory.CreateDirectory(lockDirectory);
        var path = Path.Combine(lockDirectory, $"{Stripe(identity, provider, localId):x2}.db");
        using (var lockConnection = new SqliteConnection(new SqliteConnectionStringBuilder { DataSource = path, Pooling = false }.ConnectionString))
        {
            await lockConnection.OpenAsync();
            using var command = lockConnection.CreateCommand();
            command.CommandText = "BEGIN IMMEDIATE";
            await command.ExecuteNonQueryAsync();
            var inFlight = Assert.Single(await List(client, identity), item => item.LocalId == localId && item.Provider == provider);
            Assert.Equal(UnresolvedUploadState.InFlight, inFlight.State);
            await AssertResolveFails(client, identity, localId, provider, revision, UploadReconciliationAction.VerifiedNotUploadedAllowRetry);
        }
        var after = Assert.Single(await List(client, identity), item => item.LocalId == localId && item.Provider == provider);
        Assert.Equal(UnresolvedUploadState.Unknown, after.State);
        Assert.Equal(revision, after.Revision);
    }

    private static byte Stripe(string identity, RemoteUploadProvider provider, string localId)
    {
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        hash.AppendData("qsoripper-upload-lock-v1\0"u8);
        AppendFramed(hash, identity);
        hash.AppendData([(byte)provider]);
        AppendFramed(hash, localId);
        return (byte)(hash.GetHashAndReset()[0] & 63);
    }

    private static void AppendFramed(IncrementalHash hash, string value)
    {
        var bytes = Encoding.UTF8.GetBytes(value);
        Span<byte> length = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32BigEndian(length, checked((uint)bytes.Length));
        hash.AppendData(length);
        hash.AppendData(bytes);
    }

    private static async Task InsertClaim(string database, QsoRecord qso, int provider, string revision, int? createState = null)
    {
        await using var connection = new SqliteConnection(new SqliteConnectionStringBuilder { DataSource = database, Mode = SqliteOpenMode.ReadWrite, Pooling = false }.ConnectionString);
        await connection.OpenAsync();
        await using var command = connection.CreateCommand();
        await using var transaction = await connection.BeginTransactionAsync();
        command.Transaction = (SqliteTransaction)transaction;
        command.CommandText = "INSERT INTO qso_upload_claims (local_id, provider, revision, attempted_qso, attempted_at_seconds, attempted_at_nanos, create_operation_id) VALUES ($id, $provider, $revision, $qso, $time, 0, $operation)";
        command.Parameters.AddWithValue("$id", qso.LocalId);
        command.Parameters.AddWithValue("$provider", provider);
        command.Parameters.AddWithValue("$revision", revision);
        command.Parameters.AddWithValue("$qso", qso.ToByteArray());
        command.Parameters.AddWithValue("$time", DateTimeOffset.UtcNow.ToUnixTimeSeconds());
        command.Parameters.AddWithValue("$operation", createState is null ? DBNull.Value : revision);
        Assert.Equal(1, await command.ExecuteNonQueryAsync());
        if (createState is not null)
        {
            await using var update = connection.CreateCommand();
            update.Transaction = (SqliteTransaction)transaction;
            update.CommandText = "UPDATE qso_create_operations SET qrz_sync_state = $state WHERE operation_id = $operation AND local_id = $id";
            update.Parameters.AddWithValue("$state", createState.Value);
            update.Parameters.AddWithValue("$operation", revision);
            update.Parameters.AddWithValue("$id", qso.LocalId);
            Assert.Equal(1, await update.ExecuteNonQueryAsync());
        }
        await transaction.CommitAsync();
    }

    private static async Task<QsoRecord> Create(LogbookService.LogbookServiceClient client, string callsign)
    {
        var response = await client.LogQsoAsync(new LogQsoRequest
        {
            Qso = new QsoRecord
            {
                WorkedCallsign = callsign,
                Band = Band._20M,
                Mode = Mode.Cw,
                UtcTimestamp = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 4, 15, 12, 0, 0, TimeSpan.Zero)),
                Comment = "Original upload snapshot",
            }
        });
        return await Get(client, response.LocalId);
    }

    private static async Task ReplaceFixtureRecord(string database, QsoRecord qso)
    {
        await using var connection = new SqliteConnection(new SqliteConnectionStringBuilder { DataSource = database, Mode = SqliteOpenMode.ReadWrite, Pooling = false }.ConnectionString);
        await connection.OpenAsync();
        await using var command = connection.CreateCommand();
        command.CommandText = "UPDATE qsos SET record = $record WHERE local_id = $id";
        command.Parameters.AddWithValue("$record", qso.ToByteArray());
        command.Parameters.AddWithValue("$id", qso.LocalId);
        Assert.Equal(1, await command.ExecuteNonQueryAsync());
    }

    private static async Task<(QsoRecord Qso, LogQsoOnceRequest Request)> CreateOnce(LogbookService.LogbookServiceClient client, string identity, string callsign)
    {
        var request = new LogQsoOnceRequest
        {
            OperationId = Guid.NewGuid().ToString("D"),
            ExpectedLogbookId = identity,
            // The fixture creates no provider-enabled requests. It injects the
            // stopped-upload state into the verified isolated database later.
            SyncToQrz = false,
            SyncToLotw = false,
            Qso = new QsoRecord
            {
                WorkedCallsign = callsign,
                Band = Band._20M,
                Mode = Mode.Cw,
                UtcTimestamp = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 4, 15, 12, 0, 0, TimeSpan.Zero)),
                Comment = "Original upload snapshot",
            },
        };
        var response = await client.LogQsoOnceAsync(request);
        Assert.Equal(LogQsoOnceDisposition.Inserted, response.Disposition);
        Assert.Equal(LogQsoOnceSyncState.NotRequested, response.QrzSyncState);
        return (await Get(client, response.LocalId), request);
    }

    private const string ProducerId = "CB33B460-2F07-47F1-9C6E-68E28543E0E1";

    private static async Task<ImportAdifResponse> Resend(LogbookService.LogbookServiceClient client,
        string call, string comment, bool producerId = true)
    {
        var producer = producerId ? $"<APP_POTACAT_UUID:36>{ProducerId}" : "";
        var adif = $"<CALL:{call.Length}>{call}<QSO_DATE:8>20261201<TIME_ON:6>142301<BAND:3>20M<FREQ:9>14.025123<MODE:2>CW{producer}<COMMENT:{comment.Length}>{comment}<EOR>";
        using var import = client.ImportAdif();
        await import.RequestStream.WriteAsync(new ImportAdifRequest { Refresh = true, Chunk = new AdifChunk { Data = ByteString.CopyFromUtf8(adif) } });
        await import.RequestStream.CompleteAsync();
        return await import.ResponseAsync;
    }

    private static async Task<QsoRecord> SeedExternalContact(LogbookService.LogbookServiceClient client)
    {
        Assert.Equal(1u, (await Resend(client, "W1POTA", "initial")).RecordsImported);
        using var list = client.ListQsos(new ListQsosRequest { CallsignFilter = "W1POTA" });
        var matches = new List<QsoRecord>();
        await foreach (var item in list.ResponseStream.ReadAllAsync())
        {
            matches.Add(item.Qso);
        }
        var qso = Assert.Single(matches);
        Assert.Equal(ProducerId, qso.ExtraFields["APP_POTACAT_UUID"]);
        qso.Notes = "operator text";
        await client.UpdateQsoAsync(new UpdateQsoRequest { Qso = qso });
        return qso;
    }

    private static async Task CheckExternalReplay(LogbookService.LogbookServiceClient client, string id)
    {
        var original = await Get(client, id);
        Assert.Equal(1u, (await Resend(client, "W1POTA", "initial")).RecordsSkipped);
        Assert.Equal(original, await Get(client, id));
        Assert.Equal(1u, (await Resend(client, "W1POTA", "changed")).RecordsUpdated);
        var changed = await Get(client, id);
        Assert.Equal("operator text", changed.Notes);
        Assert.Equal("changed", changed.Comment);
        var collision = await Resend(client, "W2OTHER", "invalid");
        Assert.Equal(1u, collision.RecordsSkipped);
        Assert.Contains(collision.Warnings, w => w.Contains("identity conflict", StringComparison.Ordinal));
        Assert.Equal(changed, await Get(client, id));

        changed.WorkedCallsign = "W1POT";
        await client.UpdateQsoAsync(new UpdateQsoRequest { Qso = changed });
        // Only the original fingerprint can find a locally corrected QSO without a producer key.
        Assert.Equal(1u, (await Resend(client, "W1POTA", "stale", producerId: false)).RecordsSkipped);
        Assert.Equal("W1POT", (await Get(client, id)).WorkedCallsign);
        await client.DeleteQsoAsync(new DeleteQsoRequest { LocalId = id });
        Assert.Equal(1u, (await Resend(client, "W1POTA", "stale")).RecordsSkipped);
        Assert.NotNull((await Get(client, id)).DeletedAt);
    }

    private const string PortableProducerId = "CEA35B44-3DE6-4451-97FB-5EF23EF6489F";

    private static void AssertPortableReferences(QsoRecord qso)
    {
        Assert.False(qso.HasActivationSessionId);
        Assert.Equal(PortableProducerId, qso.ExtraFields["APP_POTACAT_UUID"]);
        Assert.Equal(["US-9876", "K-1234"], qso.MyPotaRefs.ToArray());
        Assert.Equal(["US-1234", "VE-5082@CA-AB"], qso.PotaRefs.ToArray());
        Assert.Equal("W7W/KG-001", qso.MySotaRef);
        Assert.Equal("W8O/NE-001", qso.SotaRef);
        Assert.Equal("  Mixed Case  ", qso.ExtraFields["SIG_INFO"]);
        Assert.DoesNotContain("POTA_REF", qso.ExtraFields.Keys);
        Assert.DoesNotContain("MY_POTA_REF", qso.ExtraFields.Keys);
        Assert.DoesNotContain("MY_SOTA_REF", qso.ExtraFields.Keys);
        Assert.DoesNotContain("SOTA_REF", qso.ExtraFields.Keys);
    }

    private static async Task<QsoRecord> ImportPortable(LogbookService.LogbookServiceClient client, bool replay = false)
    {
        using var import = client.ImportAdif();
        // Preserve a legacy band mismatch during import, an engine switch, and an unrelated edit.
        // A reference alone cannot verify that the supplied grid belongs to the operation.
        var adif = "<CALL:6>W1AW/8<GRIDSQUARE:4>FN31<QSO_DATE:8>20260415<TIME_ON:6>120000<BAND:3>20M<FREQ:8>7.100123<MODE:2>CW"
            + $"<APP_POTACAT_UUID:36>{PortableProducerId}<POTA_REF:21>US-1234,VE-5082@CA-AB<SOTA_REF:10>W8O/NE-001"
            + "<MY_POTA_REF:14>US-9876,K-1234<MY_SOTA_REF:10>W7W/KG-001<SIG_INFO:14>  Mixed Case  <EOR>";
        await import.RequestStream.WriteAsync(new ImportAdifRequest { Chunk = new AdifChunk { Data = ByteString.CopyFromUtf8(adif) } });
        await import.RequestStream.CompleteAsync();
        var response = await import.ResponseAsync;
        Assert.Equal(replay ? 0u : 1u, response.RecordsImported);
        Assert.Equal(replay ? 1u : 0u, response.RecordsSkipped);
        if (!replay)
        {
            Assert.Contains(response.Warnings, warning => warning.Contains("unverified grid", StringComparison.OrdinalIgnoreCase));
        }
        using var list = client.ListQsos(new ListQsosRequest { CallsignFilter = "W1AW/8" });
        var matches = new List<QsoRecord>();
        await foreach (var item in list.ResponseStream.ReadAllAsync())
        {
            matches.Add(item.Qso);
        }
        var qso = Assert.Single(matches);
        AssertPortableReferences(qso);
        Assert.True(qso.WorkedGridUnverified);
        Assert.Equal(Band._20M, qso.Band);
        Assert.Equal(7_100_123ul, qso.FrequencyHz);
        return qso;
    }

    private static async Task<QsoRecord> Get(LogbookService.LogbookServiceClient client, string localId) =>
        (await client.GetQsoAsync(new GetQsoRequest { LocalId = localId })).Qso;

    private static async Task<IReadOnlyList<UnresolvedUpload>> List(LogbookService.LogbookServiceClient client, string identity) =>
        (await client.ListUnresolvedUploadsAsync(new ListUnresolvedUploadsRequest { ExpectedLogbookId = identity })).Uploads;

    private static async Task Resolve(LogbookService.LogbookServiceClient client, string identity, string localId, RemoteUploadProvider provider, string revision, UploadReconciliationAction action, string? qrzLogid = null)
    {
        var request = new ResolveUnresolvedUploadRequest { ExpectedLogbookId = identity, LocalId = localId, Provider = provider, ExpectedRevision = revision, Action = action };
        if (qrzLogid is not null)
        {
            request.QrzLogid = qrzLogid;
        }
        await client.ResolveUnresolvedUploadAsync(request);
    }

    private static async Task AssertResolveFails(LogbookService.LogbookServiceClient client, string identity, string localId, RemoteUploadProvider provider, string revision, UploadReconciliationAction action, string? qrzLogid = null) =>
        await Assert.ThrowsAsync<RpcException>(() => Resolve(client, identity, localId, provider, revision, action, qrzLogid));

    private static string Required(string name) => Environment.GetEnvironmentVariable(name) ?? throw new InvalidOperationException($"Missing {name}.");

    private static bool IsWithin(string root, string path)
    {
        var relative = Path.GetRelativePath(root, path);
        return !Path.IsPathRooted(relative) && relative != ".." && !relative.StartsWith($"..{Path.DirectorySeparatorChar}", StringComparison.Ordinal);
    }

    private sealed record FixtureState(string Identity, string QrzId, string RetryId, string LotwId, string CombinedId, string PortableId, string ExternalId, string QrzRevision, string RetryRevision, string LotwRevision, string CombinedQrzRevision, string CombinedLotwRevision, string QrzRequest, string RetryRequest);
}
