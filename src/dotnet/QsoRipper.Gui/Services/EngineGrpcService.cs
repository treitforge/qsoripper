using System;
using System.Collections.Generic;
using System.Threading;
using System.Threading.Tasks;
using Grpc.Core;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Gui.Services;

/// <summary>
/// Thin wrapper over gRPC SetupService client for the GUI layer.
/// </summary>
internal sealed class EngineGrpcService : IEngineClient, IDisposable
{
    private readonly GrpcChannel _channel;
    public Shared.Portable.IActivityClient Activities { get; }
    private readonly SetupService.SetupServiceClient _setupClient;
    private readonly LogbookService.LogbookServiceClient _logbookClient;
    private readonly LookupService.LookupServiceClient _lookupClient;
    private readonly RigControlService.RigControlServiceClient _rigClient;
    private readonly SpaceWeatherService.SpaceWeatherServiceClient _spaceWeatherClient;
    private readonly GreatCircleService.GreatCircleServiceClient _greatCircleClient;
    private readonly StationProfileService.StationProfileServiceClient _stationProfileClient;

    public EngineGrpcService(GrpcChannel channel)
    {
        _channel = channel;
        Activities = new Shared.Portable.ActivityClient(channel.CreateCallInvoker());
        _setupClient = new SetupService.SetupServiceClient(channel);
        _logbookClient = new LogbookService.LogbookServiceClient(channel);
        _lookupClient = new LookupService.LookupServiceClient(channel);
        _rigClient = new RigControlService.RigControlServiceClient(channel);
        _spaceWeatherClient = new SpaceWeatherService.SpaceWeatherServiceClient(channel);
        _greatCircleClient = new GreatCircleService.GreatCircleServiceClient(channel);
        _stationProfileClient = new StationProfileService.StationProfileServiceClient(channel);
    }

    public async Task<GetSetupWizardStateResponse> GetWizardStateAsync(CancellationToken ct = default)
    {
        return await _setupClient.GetSetupWizardStateAsync(
            new GetSetupWizardStateRequest(), cancellationToken: ct);
    }

    public async Task<ValidateSetupStepResponse> ValidateStepAsync(
        ValidateSetupStepRequest request,
        CancellationToken ct = default)
    {
        return await _setupClient.ValidateSetupStepAsync(request, cancellationToken: ct);
    }

    public async Task<TestQrzCredentialsResponse> TestQrzCredentialsAsync(
        string username,
        string password,
        CancellationToken ct = default)
    {
        return await _setupClient.TestQrzCredentialsAsync(
            new TestQrzCredentialsRequest
            {
                QrzXmlUsername = username,
                QrzXmlPassword = password,
            },
            cancellationToken: ct);
    }

    public async Task<SaveSetupResponse> SaveSetupAsync(
        SaveSetupRequest request,
        CancellationToken ct = default)
    {
        return await _setupClient.SaveSetupAsync(request, cancellationToken: ct);
    }

    public async Task<GetSetupStatusResponse> GetSetupStatusAsync(CancellationToken ct = default)
    {
        return await _setupClient.GetSetupStatusAsync(
            new GetSetupStatusRequest(), cancellationToken: ct);
    }

    public async Task<TestQrzLogbookCredentialsResponse> TestQrzLogbookCredentialsAsync(
        string apiKey,
        CancellationToken ct = default)
    {
        return await _setupClient.TestQrzLogbookCredentialsAsync(
            new TestQrzLogbookCredentialsRequest
            {
                ApiKey = apiKey,
            },
            cancellationToken: ct);
    }

    public Task<IReadOnlyList<QsoRecord>> ListQsosAsync(CancellationToken ct = default) =>
        ListQsosAsync(DeletedRecordsFilter.ActiveOnly, ct);

    public Task<IReadOnlyList<QsoRecord>> ListDeletedQsosAsync(CancellationToken ct = default) =>
        ListQsosAsync(DeletedRecordsFilter.DeletedOnly, ct);

    public async Task<RestoreQsoResponse> RestoreQsoAsync(string localId, CancellationToken ct = default) =>
        await _logbookClient.RestoreQsoAsync(new RestoreQsoRequest { LocalId = localId },
            deadline: DateTime.UtcNow.AddSeconds(15), cancellationToken: ct);

    private async Task<IReadOnlyList<QsoRecord>> ListQsosAsync(DeletedRecordsFilter filter, CancellationToken ct)
    {
        var qsos = new List<QsoRecord>();
        using var call = _logbookClient.ListQsos(
            new ListQsosRequest
            {
                Sort = QsoSortOrder.NewestFirst,
                DeletedFilter = filter
            },
            cancellationToken: ct);

        await foreach (var response in call.ResponseStream.ReadAllAsync(ct))
        {
            if (response.Qso is { } row && (row.DeletedAt is not null) == (filter == DeletedRecordsFilter.DeletedOnly))
            {
                qsos.Add(row);
            }
        }

        return qsos;
    }

    public async Task<UpdateQsoResponse> UpdateQsoAsync(
        QsoRecord qso,
        bool syncToQrz = false,
        CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(qso);

        return await _logbookClient.UpdateQsoAsync(
            new UpdateQsoRequest
            {
                Qso = qso,
                SyncToQrz = syncToQrz
            },
            cancellationToken: ct);
    }

    public async Task<MergeQsoUpdateResponse> MergeQsoUpdateAsync(
        QsoRecord baseQso,
        QsoRecord qso,
        bool syncToQrz = false,
        CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(baseQso);
        ArgumentNullException.ThrowIfNull(qso);
        return await _logbookClient.MergeQsoUpdateAsync(
            new MergeQsoUpdateRequest { BaseQso = baseQso, Qso = qso, SyncToQrz = syncToQrz },
            deadline: DateTime.UtcNow.AddSeconds(15),
            cancellationToken: ct);
    }

    public async Task<MergeQsoUpdateResponse> ResolveQsoUpdateAsync(
        QsoRecord baseQso,
        QsoRecord qso,
        QsoRecord currentQso,
        IReadOnlyList<QsoMergeResolution> resolutions,
        bool syncToQrz = false,
        CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(baseQso);
        ArgumentNullException.ThrowIfNull(qso);
        ArgumentNullException.ThrowIfNull(currentQso);
        ArgumentNullException.ThrowIfNull(resolutions);
        var request = new MergeQsoUpdateRequest
        {
            BaseQso = baseQso,
            Qso = qso,
            ResolutionCurrent = currentQso,
            SyncToQrz = syncToQrz,
        };
        request.Resolutions.AddRange(resolutions);
        return await _logbookClient.MergeQsoUpdateAsync(
            request, deadline: DateTime.UtcNow.AddSeconds(15), cancellationToken: ct);
    }

    public async Task<SyncWithQrzResponse> SyncWithQrzAsync(CancellationToken ct = default)
    {
        using var call = _logbookClient.SyncWithQrz(
            new SyncWithQrzRequest(),
            cancellationToken: ct);

        SyncWithQrzResponse? last = null;
        await foreach (var response in call.ResponseStream.ReadAllAsync(ct))
        {
            last = response;
        }

        return last ?? new SyncWithQrzResponse();
    }

    public async Task<GetSyncStatusResponse> GetSyncStatusAsync(CancellationToken ct = default)
    {
        return await _logbookClient.GetSyncStatusAsync(
            new GetSyncStatusRequest(), cancellationToken: ct);
    }

    public async Task<ListUnresolvedUploadsResponse> ListUnresolvedUploadsAsync(ListUnresolvedUploadsRequest request, CancellationToken ct = default) =>
        await _logbookClient.ListUnresolvedUploadsAsync(request, cancellationToken: ct);

    public async Task<ResolveUnresolvedUploadResponse> ResolveUnresolvedUploadAsync(ResolveUnresolvedUploadRequest request, CancellationToken ct = default) =>
        await _logbookClient.ResolveUnresolvedUploadAsync(request, cancellationToken: ct);

    public async Task<LookupResponse> LookupCallsignAsync(string callsign, CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(callsign);

        return await _lookupClient.LookupAsync(
            new LookupRequest { Callsign = callsign },
            cancellationToken: ct);
    }

    public async Task<DeleteQsoResponse> DeleteQsoAsync(
        string localId,
        bool deleteFromQrz = false,
        CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(localId);

        return await _logbookClient.DeleteQsoAsync(
            new DeleteQsoRequest
            {
                LocalId = localId,
                DeleteFromQrz = deleteFromQrz
            },
            cancellationToken: ct);
    }

    public async Task<PurgeDeletedQsosResponse> PurgeDeletedQsosAsync(
        IReadOnlyList<string>? localIds = null,
        Google.Protobuf.WellKnownTypes.Timestamp? olderThan = null,
        bool includePendingRemoteDeletes = false,
        CancellationToken ct = default)
    {
        var request = new PurgeDeletedQsosRequest
        {
            Confirm = true,
            IncludePendingRemoteDeletes = includePendingRemoteDeletes
        };

        if (localIds is not null)
        {
            request.LocalIds.AddRange(localIds);
        }

        if (olderThan is not null)
        {
            request.OlderThan = olderThan;
        }

        return await _logbookClient.PurgeDeletedQsosAsync(request, cancellationToken: ct);
    }

    public async Task<GetLogbookIdentityResponse> GetLogbookIdentityAsync(CancellationToken ct = default) =>
        await _logbookClient.GetLogbookIdentityAsync(
            new GetLogbookIdentityRequest(), deadline: DateTime.UtcNow.AddSeconds(5), cancellationToken: ct);

    public async Task<LogQsoOnceResponse> LogQsoOnceAsync(LogQsoOnceRequest request, CancellationToken ct = default) =>
        await _logbookClient.LogQsoOnceAsync(
            request, deadline: DateTime.UtcNow.AddSeconds(15), cancellationToken: ct);

    public async Task<LogQsoResponse> LogQsoAsync(
        QsoRecord qso,
        bool syncToQrz = false,
        CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(qso);

        return await _logbookClient.LogQsoAsync(
            new LogQsoRequest
            {
                Qso = qso,
                SyncToQrz = syncToQrz,
            },
            cancellationToken: ct);
    }

    public async Task<GetRigSnapshotResponse> GetRigSnapshotAsync(CancellationToken ct = default)
    {
        return await _rigClient.GetRigSnapshotAsync(
            new GetRigSnapshotRequest(), cancellationToken: ct);
    }

    public async Task<GetRigStatusResponse> GetRigStatusAsync(CancellationToken ct = default)
    {
        return await _rigClient.GetRigStatusAsync(
            new GetRigStatusRequest(), cancellationToken: ct);
    }

    public async Task<GetCurrentSpaceWeatherResponse> GetCurrentSpaceWeatherAsync(CancellationToken ct = default)
    {
        return await _spaceWeatherClient.GetCurrentSpaceWeatherAsync(
            new GetCurrentSpaceWeatherRequest(), cancellationToken: ct);
    }

    public async Task<ComputeGreatCircleResponse> ComputeGreatCircleAsync(
        ComputeGreatCircleRequest request,
        CancellationToken ct = default)
    {
        return await _greatCircleClient.ComputeGreatCircleAsync(
            request, cancellationToken: ct);
    }

    public async Task<GetActiveStationContextResponse> GetActiveStationContextAsync(CancellationToken ct = default)
    {
        return await _stationProfileClient.GetActiveStationContextAsync(
            new GetActiveStationContextRequest(), cancellationToken: ct);
    }

    public void Dispose()
    {
        _channel.Dispose();
    }
}
