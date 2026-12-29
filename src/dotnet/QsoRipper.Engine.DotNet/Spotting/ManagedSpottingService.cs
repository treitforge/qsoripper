using System.Diagnostics.CodeAnalysis;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet;

[SuppressMessage("Performance", "CA1812:Avoid uninstantiated internal classes", Justification = "Activated by ASP.NET Core gRPC.")]
internal sealed class ManagedSpottingService(SpotMonitor monitor, ManagedEngineState state) : SpottingService.SpottingServiceBase
{
    private SpotSnapshot Snapshot(SpotFilter query)
    {
        var profile = state.GetActiveStationContext().EffectiveActiveProfile;
        var origin = SpotParser.Point(profile.HasLatitude ? profile.Latitude : null,
            profile.HasLongitude ? profile.Longitude : null, profile.Grid);
        return monitor.Snapshot(query, origin, DateTimeOffset.UtcNow);
    }

    public override Task<GetDxSpotsResponse> GetDxSpots(GetDxSpotsRequest request, ServerCallContext context) =>
        Task.FromResult(new GetDxSpotsResponse
        {
            Snapshot = Snapshot(SpotMonitor.Validate(request.Filter, SpotSource.DxCluster, SpotSource.DxWeb)),
        });

    public override Task<GetPotaSpotsResponse> GetPotaSpots(GetPotaSpotsRequest request, ServerCallContext context) =>
        Task.FromResult(new GetPotaSpotsResponse { Snapshot = Snapshot(SpotMonitor.Validate(request.Filter, SpotSource.Pota)) });

    public override Task<GetSotaSpotsResponse> GetSotaSpots(GetSotaSpotsRequest request, ServerCallContext context) =>
        Task.FromResult(new GetSotaSpotsResponse { Snapshot = Snapshot(SpotMonitor.Validate(request.Filter, SpotSource.Sota)) });

    public override Task<GetSpotsResponse> GetSpots(GetSpotsRequest request, ServerCallContext context) =>
        Task.FromResult(new GetSpotsResponse { Snapshot = Snapshot(SpotMonitor.Validate(request.Filter)) });

    public override Task<GetSpotFeedStatusResponse> GetSpotFeedStatus(GetSpotFeedStatusRequest request, ServerCallContext context) =>
        Task.FromResult(new GetSpotFeedStatusResponse { Feeds = { monitor.Feeds() } });

    public override async Task StreamSpots(StreamSpotsRequest request, IServerStreamWriter<StreamSpotsResponse> responseStream, ServerCallContext context)
    {
        var query = SpotMonitor.Validate(request.Filter);
        var ct = context.CancellationToken;
        while (!ct.IsCancellationRequested)
        {
            var changed = monitor.Changed;
            await responseStream.WriteAsync(new StreamSpotsResponse { Snapshot = Snapshot(query) }, ct);
            try
            {
                await changed.WaitAsync(TimeSpan.FromSeconds(15), ct);
                await Task.Delay(250, ct);
            }
            catch (TimeoutException)
            {
                // Age, station context and expiry can change without a provider update.
            }
        }
    }
}
