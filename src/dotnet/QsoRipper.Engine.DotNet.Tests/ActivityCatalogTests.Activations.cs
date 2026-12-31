using System.Text;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Engine.Storage.Memory;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed partial class ActivityCatalogTests
{
    private readonly ManagedEngineStateTests.TestServerCallContext _context = new();

    private static StartActivationRequest StartParks() => new()
    {
        OperationId = Guid.NewGuid().ToString("D"),
        Program = Parks,
        References = { " us-0001 ", "US-0002", "US-0001" },
        Notes = "Portable test",
    };

    private ManagedEngineState WithStation()
    {
        var state = new ManagedEngineState(Path.Combine(_root, "config.toml"), new MemoryStorage());
        state.SaveStationProfile(new()
        {
            MakeActive = true,
            Profile = new StationProfile { ProfileName = "Home", StationCallsign = "K7TST", Grid = "CN87", County = "King" },
        });
        return state;
    }

    private static async Task Status(StatusCode code, Func<Task> call) =>
        Assert.Equal(code, (await Assert.ThrowsAsync<RpcException>(call)).StatusCode);

    [Fact]
    public async Task ActivationValidatesInputsBeforeWriting()
    {
        using var catalog = new ActivityCatalog(new(Parks, _root, null), new(Summits, _root, null));
        var empty = new ManagedEngineState(Path.Combine(_root, "config.toml"), new MemoryStorage());
        var service = new ManagedActivationGrpcService(empty, catalog);
        await Status(StatusCode.FailedPrecondition, () => service.StartActivation(StartParks(), _context));
        service = new ManagedActivationGrpcService(WithStation(), catalog);
        foreach (Action<StartActivationRequest> invalidate in new Action<StartActivationRequest>[]
        {
            r => r.OperationId = "",
            r => r.OperationId = Guid.Empty.ToString("D"),
            r => r.Program = (ActivityProgram)42,
            r => r.Program = Summits,
            r => r.Notes = new string('é', 2049),
            r => r.Notes = "a\0b",
            r => r.References.Clear(),
            r => r.References.AddRange(Enumerable.Repeat("US-9999", 30)),
            r => r.References.AddRange(["W7O/CC-001", "W7O/CC-002"]),
            r => r.References.Add("ÚS-0001"),
        })
        {
            var invalid = StartParks();
            invalidate(invalid);
            await Status(StatusCode.InvalidArgument, () => service.StartActivation(invalid, _context));
        }
        await Status(StatusCode.InvalidArgument, () => service.ListActivations(new() { Limit = 501 }, _context));
        await Status(StatusCode.InvalidArgument, () => service.ListActivations(new() { Offset = uint.MaxValue }, _context));
        await Status(StatusCode.InvalidArgument, () => service.SetQsoActivation(new(), _context));
        await Status(StatusCode.NotFound, () => service.GetActivation(new() { SessionId = Guid.NewGuid().ToString("D") }, _context));
        Assert.Empty((await service.ListActivations(new(), _context)).Sessions);
    }

    [Theory]
    [InlineData(ActivityProgram.Pota, "US-0001", "W7O/CC-001")]
    [InlineData(ActivityProgram.Sota, "W7O/CC-001", "US-0001")]
    public void JointVisitKeepsBothProgramsOnOneContact(ActivityProgram program, string first, string second)
    {
        var start = ActivationRules.Normalize(new StartActivationRequest
        {
            Program = program,
            OperationId = Guid.NewGuid().ToString("D"),
            References = { first, second, "US-0002" },
        });
        var session = ActivationRules.Create(new StationProfile { StationCallsign = "K7TST" }, start, null);
        Assert.Equal(first, session.StationSnapshot.ActivityLocation.Reference);
        var contact = new QsoRecord { PotaRefs = { "US-0015" }, SotaRef = "W7O/CC-002" };
        ActivationRules.Link(contact, session, false);
        Assert.Equal(["US-0001", "US-0002"], contact.MyPotaRefs.ToArray());
        Assert.Equal("W7O/CC-001", contact.MySotaRef);
        Assert.Equal(session.SessionId, contact.ActivationSessionId);
        Assert.Equal("US-0015", Assert.Single(contact.PotaRefs));
        Assert.Equal("W7O/CC-002", contact.SotaRef);
        contact.MySotaRef = "W7O/CC-009";
        Assert.Throws<InvalidOperationException>(() => ActivationRules.Link(contact, session, false));
        ActivationRules.Link(contact, session, true);
        Assert.Equal("W7O/CC-001", contact.MySotaRef);
    }

    [Fact]
    public async Task ActivationRetriesAndNewContactsKeepTheOriginalSiteAfterRefresh()
    {
        var input = Path.Combine(_root, "parks.csv");
        File.Copy(Fixture(Parks), input);
        using var catalog = new ActivityCatalog(new(Parks, _root, input), new(Summits, _root, null));
        var state = WithStation();
        var service = new ManagedActivationGrpcService(state, catalog);
        await catalog.Parks.RefreshAsync();
        var request = StartParks();
        var visit = (await service.StartActivation(request, _context)).Session;
        Assert.Equal(["US-0001", "US-0002"], visit.References.ToArray());
        Assert.Equal("K7TST", visit.StationSnapshot.OperatorCallsign);
        Assert.Equal("FN54VH", visit.StationSnapshot.Grid);
        Assert.Equal("Acadia National Park", visit.StationSnapshot.ActivityLocation.DisplayName);
        var text = await File.ReadAllTextAsync(input);
        await File.WriteAllTextAsync(input, text.Replace("Acadia National Park", "Renamed Park", StringComparison.Ordinal));
        await catalog.Parks.RefreshAsync();
        Assert.Equal("Renamed Park", (await catalog.Parks.IndexAsync())!.Lookup("US-0001")!.DisplayName);
        Assert.Equal(visit, (await service.StartActivation(request, _context)).Session);
        var conflict = request.Clone();
        conflict.Notes = "";
        await Status(StatusCode.AlreadyExists, () => service.StartActivation(conflict, _context));
        await Status(StatusCode.AlreadyExists, () => service.StartActivation(StartParks(), _context));
        var row = Save(state, new() { WorkedCallsign = "W1AW/P", PotaRefs = { "US-0015" } });
        Assert.Equal(visit.SessionId, row.ActivationSessionId);
        Assert.Equal(visit.References, row.MyPotaRefs);
        Assert.Equal("US-0015", Assert.Single(row.PotaRefs));
        Assert.Equal(visit.StationSnapshot, row.StationSnapshot);
        var details = await service.GetActivation(new() { SessionId = visit.SessionId }, _context);
        Assert.Equal(visit, details.Session);
        Assert.Equal(1UL, details.QsoCount);
        Assert.Equal(1UL, (await service.GetActiveActivation(new(), _context)).QsoCount);
    }

    [Fact]
    public async Task ActivationRetriesCannotReverseALaterChange()
    {
        using var catalog = new ActivityCatalog(new(Parks, _root, null), new(Summits, _root, null));
        var state = WithStation();
        var service = new ManagedActivationGrpcService(state, catalog);
        var request = StartParks();
        var visit = (await service.StartActivation(request, _context)).Session;
        var stop = new StopActivationRequest { SessionId = visit.SessionId };
        await Status(StatusCode.InvalidArgument, () => service.StopActivation(stop, _context));
        stop.ExpectedRevision = 1;
        state.SetSessionStationProfileOverride(new StationProfile { StationCallsign = "K7TST", OperatorCallsign = "W1AW", ProfileName = "Home" });
        Assert.Null((await service.GetActiveActivation(new(), _context)).Session);
        await Status(StatusCode.FailedPrecondition, () => service.StopActivation(stop, _context));
        state.ClearSessionStationProfileOverride();
        var closed = (await service.StopActivation(stop, _context)).Session;
        Assert.Equal(ActivationStatus.Closed, closed.Status);
        Assert.NotNull(closed.EndedAt);
        Assert.Equal(closed, (await service.StopActivation(stop, _context)).Session);
        Assert.Equal(closed, (await service.StartActivation(request, _context)).Session);
        Assert.Null((await service.GetActiveActivation(new(), _context)).Session);
        var next = (await service.StartActivation(StartParks(), _context)).Session;
        var resume = new ResumeActivationRequest { SessionId = visit.SessionId, ExpectedRevision = 2 };
        await Status(StatusCode.AlreadyExists, () => service.ResumeActivation(resume, _context));
        await service.StopActivation(new() { SessionId = next.SessionId, ExpectedRevision = 1 }, _context);
        var resumed = (await service.ResumeActivation(resume, _context)).Session;
        Assert.Equal(3UL, resumed.Revision);
        Assert.Null(resumed.EndedAt);
        Assert.Equal(resumed, (await service.ResumeActivation(resume, _context)).Session);
        await Status(StatusCode.Aborted, () => service.StopActivation(stop, _context));
    }

    [Fact]
    public async Task ActivationOwnsLocalReferencesAcrossFullEditAndMerge()
    {
        using var catalog = new ActivityCatalog(new(Parks, _root, null), new(Summits, _root, null));
        var state = WithStation();
        var service = new ManagedActivationGrpcService(state, catalog);
        var visit = (await service.StartActivation(StartParks(), _context)).Session;
        var saved = Save(state, new() { WorkedCallsign = "W1AW/P" });
        var draft = saved.Clone();
        // ADIF has whole seconds. The refresh must match this contact exactly.
        draft.UtcTimestamp.Nanos = 0;
        draft.ClearActivationSessionId();
        draft.MyPotaRefs.Clear();
        draft.PotaRefs.Add("US-0015");
        state.UpdateQso(new() { Qso = draft });
        var edited = Assert.IsType<QsoRecord>(state.GetQso(saved.LocalId));
        Assert.Equal(visit.SessionId, edited.ActivationSessionId);
        Assert.Equal(visit.References, edited.MyPotaRefs);
        Assert.Equal("US-0015", Assert.Single(edited.PotaRefs));
        draft.MyPotaRefs.Add("US-9999");
        Assert.Throws<InvalidOperationException>(() => state.MergeQsoUpdate(new() { BaseQso = edited, Qso = draft }));
        Assert.Equal(edited, state.GetQso(saved.LocalId));
        draft.Comment = "Import refresh";
        var refresh = state.ImportAdif(ManagedAdifCodec.SerializeAdiQsos([draft], false), true);
        Assert.Equal(1u, refresh.RecordsUpdated);
        var refreshed = Assert.IsType<QsoRecord>(state.GetQso(saved.LocalId));
        Assert.Equal(draft.Comment, refreshed.Comment);
        Assert.Equal(visit.SessionId, refreshed.ActivationSessionId);
        Assert.Equal(visit.References, refreshed.MyPotaRefs);
    }

    [Fact]
    public async Task ActivationOfflineSummitAndCorrectionsKeepTheSavedLocations()
    {
        using var catalog = new ActivityCatalog(new(Parks, _root, null), new(Summits, _root, null));
        var state = WithStation();
        var service = new ManagedActivationGrpcService(state, catalog);
        var old = Save(state, new() { WorkedCallsign = "K7OTHER", MySotaRef = "G/LD-003", SotaRef = "W7O/CC-002" });
        var visit = (await service.StartActivation(new()
        {
            Program = Summits,
            References = { "w7o/cc-001" },
            OperationId = Guid.NewGuid().ToString("D"),
        }, _context)).Session;
        Assert.False(visit.StationSnapshot.HasGrid);
        Assert.False(visit.StationSnapshot.HasLatitude);
        Assert.False(visit.StationSnapshot.HasCounty);
        var row = Save(state, new() { WorkedCallsign = "W1AW/P" });
        Assert.Equal("W7O/CC-001", row.MySotaRef);
        Assert.Equal(visit.StationSnapshot, row.StationSnapshot);
        var assign = new SetQsoActivationRequest { LocalId = old.LocalId, SessionId = visit.SessionId };
        await Status(StatusCode.FailedPrecondition, () => service.SetQsoActivation(assign, _context));
        assign.ReplaceLocalReferences = true;
        var linked = (await service.SetQsoActivation(assign, _context)).Qso;
        Assert.Equal(linked, (await service.SetQsoActivation(assign, _context)).Qso);
        Assert.Equal(old.StationSnapshot, linked.StationSnapshot);
        Assert.Equal(old.SotaRef, linked.SotaRef);
        Assert.Equal(row.MySotaRef, linked.MySotaRef);
        var writer = new ManagedEngineStateTests.TestServerStreamWriter<ExportActivationAdifResponse>();
        await service.ExportActivationAdif(new() { SessionId = visit.SessionId, IncludeHeader = true }, writer, _context);
        var adif = Encoding.UTF8.GetString(writer.Messages.SelectMany(r => r.Chunk.Data).ToArray());
        Assert.Equal(2, adif.Split("<MY_SOTA_REF:10>W7O/CC-001", StringSplitOptions.None).Length - 1);
        Assert.DoesNotContain(visit.SessionId, adif, StringComparison.Ordinal);
        var detach = new SetQsoActivationRequest { LocalId = old.LocalId };
        await Status(StatusCode.Aborted, () => service.SetQsoActivation(detach, _context));
        detach.ExpectedSessionId = visit.SessionId;
        var removed = (await service.SetQsoActivation(detach, _context)).Qso;
        Assert.False(removed.HasActivationSessionId);
        Assert.Equal(row.MySotaRef, removed.MySotaRef);
        var list = new ManagedEngineStateTests.TestServerStreamWriter<ListActivationQsosResponse>();
        await service.ListActivationQsos(new() { SessionId = visit.SessionId }, list, _context);
        Assert.Equal(row, Assert.Single(list.Messages).Qso);
    }
}
