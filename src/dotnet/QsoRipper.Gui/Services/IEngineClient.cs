using System.Collections.Generic;
using System.Threading;
using System.Threading.Tasks;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Gui.Services;

internal interface IEngineClient
{
    Shared.Portable.IActivityClient? Activities => null;

    Task<GetSetupWizardStateResponse> GetWizardStateAsync(CancellationToken ct = default);

    Task<ValidateSetupStepResponse> ValidateStepAsync(
        ValidateSetupStepRequest request,
        CancellationToken ct = default);

    Task<TestQrzCredentialsResponse> TestQrzCredentialsAsync(
        string username,
        string password,
        CancellationToken ct = default);

    Task<SaveSetupResponse> SaveSetupAsync(
        SaveSetupRequest request,
        CancellationToken ct = default);

    Task<GetSetupStatusResponse> GetSetupStatusAsync(CancellationToken ct = default);

    Task<TestQrzLogbookCredentialsResponse> TestQrzLogbookCredentialsAsync(
        string apiKey,
        CancellationToken ct = default);

    Task<IReadOnlyList<QsoRecord>> ListQsosAsync(CancellationToken ct = default);

    Task<IReadOnlyList<QsoRecord>> ListDeletedQsosAsync(CancellationToken ct = default) =>
        Task.FromException<IReadOnlyList<QsoRecord>>(new RpcException(new Status(StatusCode.Unimplemented, "Trash is unavailable.")));

    Task<RestoreQsoResponse> RestoreQsoAsync(string localId, CancellationToken ct = default) =>
        Task.FromException<RestoreQsoResponse>(new RpcException(new Status(StatusCode.Unimplemented, "Restore is unavailable.")));

    Task<UpdateQsoResponse> UpdateQsoAsync(
        QsoRecord qso,
        bool syncToQrz = false,
        CancellationToken ct = default);

    Task<MergeQsoUpdateResponse> MergeQsoUpdateAsync(
        QsoRecord baseQso,
        QsoRecord qso,
        bool syncToQrz = false,
        CancellationToken ct = default) => Task.FromException<MergeQsoUpdateResponse>(
            new RpcException(new Status(StatusCode.Unimplemented, "Protected QSO edits are not available.")));

    Task<MergeQsoUpdateResponse> ResolveQsoUpdateAsync(
        QsoRecord baseQso,
        QsoRecord qso,
        QsoRecord currentQso,
        IReadOnlyList<QsoMergeResolution> resolutions,
        bool syncToQrz = false,
        CancellationToken ct = default) => Task.FromException<MergeQsoUpdateResponse>(
            new RpcException(new Status(StatusCode.Unimplemented, "Protected QSO edits are not available.")));

    Task<SyncWithQrzResponse> SyncWithQrzAsync(CancellationToken ct = default);

    Task<GetSyncStatusResponse> GetSyncStatusAsync(CancellationToken ct = default);

    Task<ListUnresolvedUploadsResponse> ListUnresolvedUploadsAsync(ListUnresolvedUploadsRequest request, CancellationToken ct = default) =>
        Task.FromException<ListUnresolvedUploadsResponse>(new RpcException(new Status(StatusCode.Unimplemented, "Upload review is not available.")));

    Task<ResolveUnresolvedUploadResponse> ResolveUnresolvedUploadAsync(ResolveUnresolvedUploadRequest request, CancellationToken ct = default) =>
        Task.FromException<ResolveUnresolvedUploadResponse>(new RpcException(new Status(StatusCode.Unimplemented, "Upload review is not available.")));

    Task<LookupResponse> LookupCallsignAsync(string callsign, CancellationToken ct = default);

    Task<DeleteQsoResponse> DeleteQsoAsync(string localId, bool deleteFromQrz = false, CancellationToken ct = default);

    Task<PurgeDeletedQsosResponse> PurgeDeletedQsosAsync(IReadOnlyList<string>? localIds = null, Google.Protobuf.WellKnownTypes.Timestamp? olderThan = null, bool includePendingRemoteDeletes = false, CancellationToken ct = default);

    Task<LogQsoResponse> LogQsoAsync(QsoRecord qso, bool syncToQrz = false, CancellationToken ct = default);

    Task<GetLogbookIdentityResponse> GetLogbookIdentityAsync(CancellationToken ct = default) =>
        Task.FromException<GetLogbookIdentityResponse>(new RpcException(new Status(StatusCode.Unimplemented, "Safe QSO logging is not available.")));

    Task<LogQsoOnceResponse> LogQsoOnceAsync(LogQsoOnceRequest request, CancellationToken ct = default) =>
        Task.FromException<LogQsoOnceResponse>(new RpcException(new Status(StatusCode.Unimplemented, "Safe QSO logging is not available.")));

    Task<GetRigSnapshotResponse> GetRigSnapshotAsync(CancellationToken ct = default);

    Task<GetRigStatusResponse> GetRigStatusAsync(CancellationToken ct = default);

    Task<GetCurrentSpaceWeatherResponse> GetCurrentSpaceWeatherAsync(CancellationToken ct = default);

    Task<ComputeGreatCircleResponse> ComputeGreatCircleAsync(
        ComputeGreatCircleRequest request,
        CancellationToken ct = default);

    Task<GetActiveStationContextResponse> GetActiveStationContextAsync(CancellationToken ct = default);
}
