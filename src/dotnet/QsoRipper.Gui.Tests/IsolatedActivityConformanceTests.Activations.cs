using System.Text;
using Google.Protobuf;
using Grpc.Core;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Services;
using Log = QsoRipper.Services.LogbookService.LogbookServiceClient;
using Sessions = QsoRipper.Services.ActivationService.ActivationServiceClient;

namespace QsoRipper.Gui.Tests;

public sealed partial class IsolatedActivityConformanceTests
{
    [IsolatedMergeFact]
    public async Task ActivationSessionsSurviveEngineSwitch()
    {
        using var channel = ConnectToFixture(out var root);
        await VerifyFixture(channel, root);
        var sessions = new Sessions(channel);
        var log = new Log(channel);
        var phase = Environment.GetEnvironmentVariable("QSORIPPER_ONCE_TEST_PHASE");
        var path = phase is "seed" or "replay"
            ? Path.GetFullPath(Required("QSORIPPER_ONCE_TEST_STATE")) + ".activation"
            : Path.Combine(root, "activation-" + Guid.NewGuid().ToString("N"));
        Assert.True(IsWithin(root, path));
        if (phase != "replay")
        {
            await SeedActivation(channel, sessions, log, path);
            if (phase == "seed")
            { return; }
        }

        var visit = ActivationSession.Parser.ParseFrom(await File.ReadAllBytesAsync(path));
        var start = StartParks(visit.StartOperationId);
        var active = await sessions.GetActiveActivationAsync(new GetActiveActivationRequest());
        Assert.Equal(visit, active.Session);
        Assert.Equal(1UL, active.QsoCount);
        Assert.Equal(visit, (await sessions.StartActivationAsync(start)).Session);
        Assert.Equal(visit, (await sessions.GetActivationAsync(new GetActivationRequest { SessionId = visit.SessionId })).Session);
        var request = LogQsoOnceRequest.Parser.ParseFrom(await File.ReadAllBytesAsync(path + ".request"));
        var saved = await log.LogQsoOnceAsync(request);
        Assert.Equal(LogQsoOnceDisposition.Replayed, saved.Disposition);
        var row = await Get(log, saved.LocalId);
        Assert.Equal(visit.SessionId, row.ActivationSessionId);
        Assert.Equal(visit.StationSnapshot, row.StationSnapshot);
        Assert.Equal(visit.References, row.MyPotaRefs);
        Assert.Equal("US-0015", Assert.Single(row.PotaRefs));
        Assert.False(row.HasWorkedGrid);

        await VerifyActivationContext(channel, visit);
        await VerifyActivationLifecycle(sessions, log, visit, request);
        await VerifyCorrections(sessions, log, visit, row);
        await VerifyDesktopActivationAsync(channel, root);
    }

    private static StartActivationRequest StartParks(string operation) => new()
    {
        OperationId = operation,
        Program = Parks,
        References = { " us-0001 ", "US-0002", "us-0001" },
        Notes = "Two parks",
    };

    private static async Task SeedActivation(GrpcChannel channel, Sessions sessions, Log log, string path)
    {
        Assert.Null((await sessions.GetActiveActivationAsync(new GetActiveActivationRequest())).Session);
        var start = StartParks(Guid.NewGuid().ToString("D"));
        var replies = await Task.WhenAll(Enumerable.Range(0, 4).Select(_ => sessions.StartActivationAsync(start).ResponseAsync));
        var visit = replies[0].Session;
        Assert.All(replies, r => Assert.Equal(visit, r.Session));
        Assert.Equal(1UL, visit.Revision);
        Assert.Equal(ActivationStatus.Active, visit.Status);
        Assert.Equal(["US-0001", "US-0002"], visit.References.ToArray());
        Assert.Equal("Acadia National Park", visit.StationSnapshot.ActivityLocation.DisplayName);
        Assert.Equal("FN54VH", visit.StationSnapshot.Grid);
        Assert.Equal("K7TST", visit.StationSnapshot.StationCallsign);
        Assert.Equal("K7TST", visit.StationSnapshot.OperatorCallsign);
        var conflict = start.Clone();
        conflict.Notes = "Different request";
        await AssertStatus(StatusCode.AlreadyExists, () => sessions.StartActivationAsync(conflict).ResponseAsync);
        await AssertStatus(StatusCode.AlreadyExists, () => sessions.StartActivationAsync(StartParks(Guid.NewGuid().ToString("D"))).ResponseAsync);
        await AssertStatus(StatusCode.FailedPrecondition, () => new ActivityCatalogService.ActivityCatalogServiceClient(channel)
            .ClearActivityLocationAsync(new ClearActivityLocationRequest()).ResponseAsync);

        var input = Contact("W1VIS/P");
        input.PotaRefs.Add("US-0015");
        input.ActivationSessionId = Guid.NewGuid().ToString("D");
        var request = new LogQsoOnceRequest
        {
            Qso = input,
            OperationId = Guid.NewGuid().ToString("D"),
            ExpectedLogbookId = (await log.GetLogbookIdentityAsync(new GetLogbookIdentityRequest())).LogbookId,
        };
        var result = await log.LogQsoOnceAsync(request);
        Assert.Equal(LogQsoOnceDisposition.Inserted, result.Disposition);
        var saved = await Get(log, result.LocalId);
        Assert.Equal(visit.SessionId, saved.ActivationSessionId);
        Assert.Equal(visit.StationSnapshot, saved.StationSnapshot);
        await File.WriteAllBytesAsync(path, visit.ToByteArray());
        await File.WriteAllBytesAsync(path + ".request", request.ToByteArray());
        await ImportWithoutLink(log);
        Assert.Equal(result.LocalId, Assert.Single(await Contacts(sessions, visit.SessionId)).LocalId);
    }

    private static async Task VerifyActivationContext(GrpcChannel channel, ActivationSession visit)
    {
        var stations = new StationProfileService.StationProfileServiceClient(channel);
        var active = (await stations.GetActiveStationContextAsync(new GetActiveStationContextRequest())).Context;
        Assert.Equal(visit.SessionId, active.ActivationSessionId);
        Assert.Equal("FN54VH", active.EffectiveActiveProfile.Grid);
        Assert.Equal(visit.StationSnapshot.ActivityLocation, active.ActivityLocation);
        Assert.NotEqual(active.EffectiveActiveProfile.Grid, active.PersistedActiveProfile.Grid);
        var control = new DeveloperControlService.DeveloperControlServiceClient(channel);
        Assert.Equal("FN54VH", (await control.GetRuntimeConfigAsync(new GetRuntimeConfigRequest())).Snapshot.ActiveStationProfile.Grid);

        var other = active.PersistedActiveProfile.Clone();
        other.OperatorCallsign = "K7ALT";
        var switched = (await stations.SetSessionStationProfileOverrideAsync(
            new SetSessionStationProfileOverrideRequest { Profile = other })).Context;
        Assert.False(switched.HasActivationSessionId);
        var restored = (await stations.ClearSessionStationProfileOverrideAsync(new ClearSessionStationProfileOverrideRequest())).Context;
        Assert.Equal(visit.SessionId, restored.ActivationSessionId);
    }

    private static async Task VerifyActivationLifecycle(Sessions sessions, Log log, ActivationSession visit, LogQsoOnceRequest original)
    {
        var stop = new StopActivationRequest { SessionId = visit.SessionId, ExpectedRevision = visit.Revision };
        var closed = (await sessions.StopActivationAsync(stop)).Session;
        Assert.Equal(ActivationStatus.Closed, closed.Status);
        Assert.Equal(2UL, closed.Revision);
        Assert.NotNull(closed.EndedAt);
        Assert.Equal(closed, (await sessions.StopActivationAsync(stop)).Session);
        Assert.Equal(closed, (await sessions.StartActivationAsync(StartParks(visit.StartOperationId))).Session);
        Assert.Null((await sessions.GetActiveActivationAsync(new GetActiveActivationRequest())).Session);

        var next = (await sessions.StartActivationAsync(StartParks(Guid.NewGuid().ToString("D")))).Session;
        Assert.NotEqual(visit.SessionId, next.SessionId);
        var resume = new ResumeActivationRequest { SessionId = visit.SessionId, ExpectedRevision = closed.Revision };
        await AssertStatus(StatusCode.AlreadyExists, () => sessions.ResumeActivationAsync(resume).ResponseAsync);
        var other = await log.LogQsoAsync(new LogQsoRequest { Qso = Contact("W1OTHER") });
        Assert.Equal(next.SessionId, (await Get(log, other.LocalId)).ActivationSessionId);
        Assert.Equal(LogQsoOnceDisposition.Replayed, (await log.LogQsoOnceAsync(original)).Disposition);
        Assert.Equal(other.LocalId, Assert.Single(await Contacts(sessions, next.SessionId)).LocalId);
        var page = await sessions.ListActivationsAsync(new ListActivationsRequest { Limit = 1, Offset = 1 });
        Assert.Single(page.Sessions);
        await sessions.StopActivationAsync(new StopActivationRequest { SessionId = next.SessionId, ExpectedRevision = 1 });
        var reopened = (await sessions.ResumeActivationAsync(resume)).Session;
        Assert.Equal(3UL, reopened.Revision);
        Assert.Null(reopened.EndedAt);
        Assert.Equal(visit.StationSnapshot, reopened.StationSnapshot);
        Assert.Equal(reopened, (await sessions.ResumeActivationAsync(resume)).Session);
        await AssertStatus(StatusCode.Aborted, () => sessions.StopActivationAsync(stop).ResponseAsync);
        stop.ExpectedRevision = reopened.Revision;
        await sessions.StopActivationAsync(stop);
    }

    private static async Task VerifyCorrections(Sessions sessions, Log log, ActivationSession visit, QsoRecord saved)
    {
        var draft = saved.Clone();
        draft.ClearActivationSessionId();
        draft.MyPotaRefs.Clear();
        draft.Comment = "Keep membership";
        await log.UpdateQsoAsync(new UpdateQsoRequest { Qso = draft });
        var edited = await Get(log, saved.LocalId);
        Assert.Equal(visit.SessionId, edited.ActivationSessionId);
        Assert.Equal(visit.References, edited.MyPotaRefs);
        draft.MyPotaRefs.Add("US-9999");
        await AssertStatus(StatusCode.InvalidArgument, () => log.UpdateQsoAsync(new UpdateQsoRequest { Qso = draft }).ResponseAsync);
        await AssertStatus(StatusCode.InvalidArgument, () => log.MergeQsoUpdateAsync(
            new MergeQsoUpdateRequest { BaseQso = edited, Qso = draft }).ResponseAsync);

        var home = Contact("W1LATE");
        home.ActivationSessionId = visit.SessionId;
        var late = await Get(log, (await log.LogQsoAsync(new LogQsoRequest { Qso = home })).LocalId);
        Assert.False(late.HasActivationSessionId);
        var link = new SetQsoActivationRequest { LocalId = late.LocalId, SessionId = visit.SessionId };
        var corrected = (await sessions.SetQsoActivationAsync(link)).Qso;
        Assert.Equal(late.StationSnapshot, corrected.StationSnapshot);
        Assert.Equal(visit.References, corrected.MyPotaRefs);
        Assert.Equal(corrected, (await sessions.SetQsoActivationAsync(link)).Qso);
        Assert.Equal(2, (await Contacts(sessions, visit.SessionId)).Count);
        var detach = new SetQsoActivationRequest { LocalId = late.LocalId };
        await AssertStatus(StatusCode.Aborted, () => sessions.SetQsoActivationAsync(detach).ResponseAsync);
        detach.ExpectedSessionId = visit.SessionId;
        var detached = (await sessions.SetQsoActivationAsync(detach)).Qso;
        Assert.False(detached.HasActivationSessionId);
        Assert.Equal(visit.References, detached.MyPotaRefs);

        var adif = await Export(sessions, visit.SessionId);
        Assert.Contains("W1VIS/P", adif, StringComparison.Ordinal);
        Assert.Contains("<MY_POTA_REF:15>US-0001,US-0002", adif, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("<POTA_REF:7>US-0015", adif, StringComparison.OrdinalIgnoreCase);
        Assert.DoesNotContain(visit.SessionId, adif, StringComparison.Ordinal);
        Assert.DoesNotContain("W1OTHER", adif, StringComparison.Ordinal);
        Assert.DoesNotContain("W1LATE", adif, StringComparison.Ordinal);
        Assert.DoesNotContain("W1ADIF", adif, StringComparison.Ordinal);

        var delete = new DeleteQsoRequest { LocalId = saved.LocalId };
        await log.DeleteQsoAsync(delete);
        Assert.Empty(await Contacts(sessions, visit.SessionId));
        var details = new GetActivationRequest { SessionId = visit.SessionId };
        var empty = await sessions.GetActivationAsync(details);
        Assert.True(empty.HasQsoCount);
        Assert.Equal(0UL, empty.QsoCount);
        Assert.DoesNotContain("W1VIS/P", await Export(sessions, visit.SessionId), StringComparison.Ordinal);
        Assert.NotNull(Assert.Single(await Contacts(sessions, visit.SessionId, true)).DeletedAt);
        await AssertStatus(StatusCode.FailedPrecondition, () => sessions.SetQsoActivationAsync(
            new SetQsoActivationRequest { LocalId = saved.LocalId, ExpectedSessionId = visit.SessionId }).ResponseAsync);
        await log.RestoreQsoAsync(new RestoreQsoRequest { LocalId = saved.LocalId });
        Assert.Equal(1UL, (await sessions.GetActivationAsync(details)).QsoCount);
        Assert.Equal(saved.LocalId, Assert.Single(await Contacts(sessions, visit.SessionId)).LocalId);
        await log.DeleteQsoAsync(delete);
        await log.PurgeDeletedQsosAsync(new PurgeDeletedQsosRequest { Confirm = true, LocalIds = { saved.LocalId } });
        Assert.Empty(await Contacts(sessions, visit.SessionId, true));
        Assert.Equal(ActivationStatus.Closed, (await sessions.GetActivationAsync(new GetActivationRequest { SessionId = visit.SessionId })).Session.Status);
    }

    private static async Task ImportWithoutLink(Log log)
    {
        using var import = log.ImportAdif();
        const string adif = "<CALL:6>W1ADIF<STATION_CALLSIGN:5>K7TST<QSO_DATE:8>20261201<TIME_ON:6>111111<BAND:3>20M<MODE:2>CW<MY_POTA_REF:15>US-0001,US-0002<EOR>";
        await import.RequestStream.WriteAsync(new ImportAdifRequest { Chunk = new AdifChunk { Data = ByteString.CopyFromUtf8(adif) } });
        await import.RequestStream.CompleteAsync();
        Assert.Equal(1u, (await import.ResponseAsync).RecordsImported);
        using var rows = log.ListQsos(new ListQsosRequest { CallsignFilter = "W1ADIF" });
        Assert.True(await rows.ResponseStream.MoveNext(default));
        Assert.False(rows.ResponseStream.Current.Qso.HasActivationSessionId);
        Assert.Null(rows.ResponseStream.Current.Qso.StationSnapshot?.ActivityLocation);
    }

    private static async Task<List<QsoRecord>> Contacts(Sessions sessions, string id, bool includeDeleted = false)
    {
        using var list = sessions.ListActivationQsos(new ListActivationQsosRequest { SessionId = id, IncludeDeleted = includeDeleted });
        var rows = new List<QsoRecord>();
        await foreach (var item in list.ResponseStream.ReadAllAsync())
        { rows.Add(item.Qso); }
        return rows;
    }

    private static async Task<string> Export(Sessions sessions, string id)
    {
        using var stream = sessions.ExportActivationAdif(new ExportActivationAdifRequest { SessionId = id });
        using var payload = new MemoryStream();
        await foreach (var item in stream.ResponseStream.ReadAllAsync())
        { item.Chunk.Data.WriteTo(payload); }
        return Encoding.UTF8.GetString(payload.ToArray());
    }

    private static async Task AssertStatus(StatusCode code, Func<Task> call) =>
        Assert.Equal(code, (await Assert.ThrowsAsync<RpcException>(call)).StatusCode);
}
