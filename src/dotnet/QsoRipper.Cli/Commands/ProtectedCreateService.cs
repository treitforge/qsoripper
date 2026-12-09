using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Cli.Commands;

internal sealed record PendingCreateOutcome(string Status, string? OperationId = null, string? LocalId = null, int QsoState = 0);

internal sealed class ProtectedCreateService(
    PendingCreateJournal journal,
    Func<Task<string>> getIdentity,
    Func<LogQsoOnceRequest, Task<LogQsoOnceResponse>> send)
{
    public async Task<PendingCreateOutcome> StartAsync(QsoRecord qso)
    {
        string identity;
        try
        { identity = await getIdentity(); }
        catch (Exception ex) when (ex is RpcException or OperationCanceledException or IOException or TimeoutException)
        { return new("not_sent"); }
        if (!Guid.TryParseExact(identity, "D", out var logbook) || logbook == Guid.Empty ||
            !string.Equals(identity, logbook.ToString("D"), StringComparison.Ordinal))
        { return new("not_sent"); }

        var request = new LogQsoOnceRequest
        {
            OperationId = Guid.NewGuid().ToString("D"),
            ExpectedLogbookId = identity,
            Qso = qso.Clone(),
        };
        try
        { journal.Persist(request); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        { return new("not_sent"); }
        return await SendAsync(request);
    }

    public async Task<PendingCreateOutcome> RetryAsync(string operationId)
    {
        LogQsoOnceRequest? request;
        try
        { request = journal.Load().FirstOrDefault(item => string.Equals(item.OperationId, operationId, StringComparison.Ordinal)); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        { return new("unavailable"); }
        if (request is null)
        { return new("not_found"); }
        if (request.SyncToQrz || request.SyncToLotw)
        { return new("unsupported", operationId); }
        string identity;
        try
        { identity = await getIdentity(); }
        catch (Exception ex) when (ex is RpcException or OperationCanceledException or IOException or TimeoutException)
        { return new("unavailable", operationId); }
        if (!string.Equals(identity, request.ExpectedLogbookId, StringComparison.Ordinal))
        { return new("different_logbook", operationId); }
        return await SendAsync(request);
    }

    private async Task<PendingCreateOutcome> SendAsync(LogQsoOnceRequest request)
    {
        try
        {
            var response = await send(request.Clone());
            if (response.Disposition == LogQsoOnceDisposition.Rejected)
            {
                if (response.LocalId.Length != 0 || response.QsoState != LogQsoOnceQsoState.Unspecified ||
                    response.QrzSyncState != LogQsoOnceSyncState.Unspecified ||
                    response.LotwSyncState != LogQsoOnceSyncState.Unspecified || response.HasQrzLogid ||
                    response.HasQrzSyncError || response.HasLotwSyncError)
                { return new("unknown", request.OperationId); }
                return new("rejected", request.OperationId);
            }
            if (!Guid.TryParseExact(response.LocalId, "D", out var localId) || localId == Guid.Empty ||
                response.QsoState is < LogQsoOnceQsoState.Active or > LogQsoOnceQsoState.Purged ||
                response.Disposition is < LogQsoOnceDisposition.Inserted or > LogQsoOnceDisposition.Replayed ||
                !ValidSyncState(request.SyncToQrz, response.QrzSyncState) ||
                !ValidSyncState(request.SyncToLotw, response.LotwSyncState))
            { return new("unknown", request.OperationId); }
            // The caller acknowledges only after its UI has accepted the result.
            return new("saved", request.OperationId, response.LocalId, (int)response.QsoState);
        }
        catch (RpcException ex) when (ex.StatusCode == StatusCode.Unimplemented)
        { return new("unsupported", request.OperationId); }
        catch (Exception ex) when (ex is RpcException or OperationCanceledException or IOException or TimeoutException)
        { return new("unknown", request.OperationId); }
    }

    private static bool ValidSyncState(bool requested, LogQsoOnceSyncState state) => requested
        ? state is LogQsoOnceSyncState.Succeeded or LogQsoOnceSyncState.Unknown
        : state == LogQsoOnceSyncState.NotRequested;
}
