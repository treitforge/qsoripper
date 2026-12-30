using System.Runtime.CompilerServices;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Shared.Portable;

internal interface ISpotClient
{
    Task<SpotSnapshot> GetSpotsAsync(CancellationToken ct) =>
        Task.FromException<SpotSnapshot>(new RpcException(new Status(StatusCode.Unimplemented, "")));

    Task<GetSpotContextResponse> GetSpotContextAsync(Spot spot, CancellationToken ct) =>
        Task.FromException<GetSpotContextResponse>(new RpcException(new Status(StatusCode.Unimplemented, "")));

    Task<TuneSpotResponse> TuneSpotAsync(Spot spot, CancellationToken ct) =>
        Task.FromException<TuneSpotResponse>(new RpcException(new Status(StatusCode.Unimplemented, "")));

    Task<MatchSotaSpotResponse> MatchSummitAsync(MatchSotaSpotRequest query, CancellationToken ct) =>
        Task.FromException<MatchSotaSpotResponse>(new RpcException(new Status(StatusCode.Unimplemented, "")));

    Task<MatchPotaSpotResponse> MatchSpotAsync(MatchPotaSpotRequest query, CancellationToken ct) =>
        Task.FromException<MatchPotaSpotResponse>(new RpcException(new Status(StatusCode.Unimplemented, "")));
}

internal interface IActivityClient : ISpotClient
{
    Task<GetActiveActivationResponse> ActiveAsync(CancellationToken ct);
    Task<GetActivationResponse> GetAsync(string id, CancellationToken ct);
    Task<ListActivationsResponse> ListAsync(uint offset, uint limit, CancellationToken ct);
    Task<ActivationSession> StartAsync(StartActivationRequest request, CancellationToken ct);
    Task<ActivationSession> TransitionAsync(ActivationSession session, bool resume, CancellationToken ct);
    Task<QsoRecord> AssignAsync(SetQsoActivationRequest request, CancellationToken ct);
    IAsyncEnumerable<QsoRecord> MembersAsync(string id, CancellationToken ct);
    Task ExportAsync(string id, string output, CancellationToken ct);
    Task<ActivityLocation?> LookupAsync(ActivityProgram program, string reference, CancellationToken ct);
    Task<SearchActivitiesResponse> SearchAsync(ActivityProgram program, string query, CancellationToken ct);
    Task<ActivityCatalogStatus> CatalogAsync(ActivityProgram program, bool refresh, CancellationToken ct);
}

internal sealed class ActivityClient(CallInvoker invoker) : IActivityClient
{
    private readonly ActivationService.ActivationServiceClient _visits = new(invoker);
    private readonly ActivityCatalogService.ActivityCatalogServiceClient _sites = new(invoker);
    private readonly PotaSpotService.PotaSpotServiceClient _spots = new(invoker);
    private readonly SotaSpotService.SotaSpotServiceClient _summits = new(invoker);
    private readonly SpottingService.SpottingServiceClient _live = new(invoker);

    public async Task<SpotSnapshot> GetSpotsAsync(CancellationToken ct) =>
        (await _live.GetSpotsAsync(new GetSpotsRequest
        {
            Filter = new SpotFilter { Sources = { SpotSource.Pota, SpotSource.Sota }, Limit = 1000 },
        }, deadline: Deadline, cancellationToken: ct)).Snapshot;

    public Task<GetSpotContextResponse> GetSpotContextAsync(Spot spot, CancellationToken ct) =>
        _live.GetSpotContextAsync(new() { Spot = spot }, deadline: Deadline, cancellationToken: ct).ResponseAsync;

    public Task<TuneSpotResponse> TuneSpotAsync(Spot spot, CancellationToken ct) =>
        _live.TuneSpotAsync(new() { Spot = spot }, deadline: Deadline, cancellationToken: ct).ResponseAsync;

    public Task<MatchSotaSpotResponse> MatchSummitAsync(MatchSotaSpotRequest query, CancellationToken ct) =>
        _summits.MatchSotaSpotAsync(query, deadline: Deadline, cancellationToken: ct).ResponseAsync;

    public Task<MatchPotaSpotResponse> MatchSpotAsync(MatchPotaSpotRequest query, CancellationToken ct) =>
        _spots.MatchPotaSpotAsync(query, deadline: Deadline, cancellationToken: ct).ResponseAsync;

    private static DateTime Deadline => DateTime.UtcNow.AddSeconds(5);

    public Task<GetActiveActivationResponse> ActiveAsync(CancellationToken ct) =>
        _visits.GetActiveActivationAsync(new(), deadline: Deadline, cancellationToken: ct).ResponseAsync;

    public Task<GetActivationResponse> GetAsync(string id, CancellationToken ct) =>
        _visits.GetActivationAsync(new() { SessionId = id }, deadline: Deadline, cancellationToken: ct).ResponseAsync;

    public Task<ListActivationsResponse> ListAsync(uint offset, uint limit, CancellationToken ct) =>
        _visits.ListActivationsAsync(new() { Offset = offset, Limit = limit }, deadline: Deadline, cancellationToken: ct).ResponseAsync;

    public async Task<ActivationSession> StartAsync(StartActivationRequest request, CancellationToken ct) =>
        (await _visits.StartActivationAsync(request, deadline: Deadline, cancellationToken: ct)).Session;

    public async Task<ActivationSession> TransitionAsync(ActivationSession session, bool resume, CancellationToken ct) =>
        resume
            ? (await _visits.ResumeActivationAsync(new() { SessionId = session.SessionId, ExpectedRevision = session.Revision },
                deadline: Deadline, cancellationToken: ct)).Session
            : (await _visits.StopActivationAsync(new() { SessionId = session.SessionId, ExpectedRevision = session.Revision },
                deadline: Deadline, cancellationToken: ct)).Session;

    public async Task<QsoRecord> AssignAsync(SetQsoActivationRequest request, CancellationToken ct) =>
        (await _visits.SetQsoActivationAsync(request, deadline: Deadline, cancellationToken: ct)).Qso;

    public async IAsyncEnumerable<QsoRecord> MembersAsync(string id, [EnumeratorCancellation] CancellationToken ct)
    {
        const uint pageSize = 250;
        var request = new ListActivationQsosRequest { SessionId = id, Limit = pageSize };
        while (true)
        {
            using var call = _visits.ListActivationQsos(request, deadline: DateTime.UtcNow.AddSeconds(30), cancellationToken: ct);
            uint rows = 0;
            await foreach (var item in call.ResponseStream.ReadAllAsync(ct))
            {
                yield return item.Qso;
                rows++;
            }
            if (rows < pageSize)
            {
                yield break;
            }
            request.Offset += rows;
        }
    }

    public async Task ExportAsync(string id, string output, CancellationToken ct)
    {
        var request = new ExportActivationAdifRequest { SessionId = id, IncludeHeader = true };
        using var call = _visits.ExportActivationAdif(request, deadline: DateTime.UtcNow.AddMinutes(2), cancellationToken: ct);
        await SaveAdifAsync(output, call.ResponseStream.ReadAllAsync(ct), ct);
    }

    // Publish only a completed stream. A failed export must leave a previous file intact.
    internal static async Task SaveAdifAsync(string output, IAsyncEnumerable<ExportActivationAdifResponse> items, CancellationToken ct)
    {
        string path = Path.GetFullPath(output);
        if (File.Exists(path) || Directory.Exists(path))
        {
            throw new IOException("Choose a new output file. The selected path already exists.");
        }
        string staging = Path.Combine(Path.GetDirectoryName(path)!, Path.GetRandomFileName());
        var options = new FileStreamOptions { Access = FileAccess.Write, Mode = FileMode.CreateNew, Options = FileOptions.Asynchronous };
        if (!OperatingSystem.IsWindows())
        {
            options.UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite;
        }
        var file = new FileStream(staging, options);
        try
        {
            await using (file)
            {
                await foreach (var item in items.WithCancellation(ct))
                {
                    if (item.Chunk is null)
                    {
                        throw new InvalidDataException("The engine returned an incomplete export.");
                    }
                    await file.WriteAsync(item.Chunk.Data.Memory, ct);
                }
                if (file.Position == 0)
                {
                    throw new InvalidDataException("The engine returned an empty export.");
                }
            }
            ct.ThrowIfCancellationRequested();
            File.Move(staging, path);
        }
        catch
        {
            File.Delete(staging);
            throw;
        }
    }

    public async Task<ActivityLocation?> LookupAsync(ActivityProgram program, string reference, CancellationToken ct) =>
        (await _sites.LookupActivityAsync(new() { Program = program, Reference = reference },
            deadline: Deadline, cancellationToken: ct)).Location;

    public Task<SearchActivitiesResponse> SearchAsync(ActivityProgram program, string query, CancellationToken ct) =>
        _sites.SearchActivitiesAsync(new() { Program = program, Query = query, Limit = 20 },
            deadline: Deadline, cancellationToken: ct).ResponseAsync;

    public async Task<ActivityCatalogStatus> CatalogAsync(ActivityProgram program, bool refresh, CancellationToken ct) =>
        refresh
            ? (await _sites.RefreshActivityCatalogAsync(new() { Program = program },
                deadline: DateTime.UtcNow.AddMinutes(2), cancellationToken: ct)).Status
            : (await _sites.GetActivityCatalogStatusAsync(new() { Program = program }, deadline: Deadline, cancellationToken: ct)).Status;
}
