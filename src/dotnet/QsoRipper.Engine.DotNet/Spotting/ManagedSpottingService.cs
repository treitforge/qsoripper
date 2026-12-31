using System.Diagnostics.CodeAnalysis;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Engine.RigControl;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet;

[SuppressMessage("Performance", "CA1812:Avoid uninstantiated internal classes", Justification = "Activated by ASP.NET Core gRPC.")]
internal sealed class ManagedSpottingService(SpotMonitor monitor, ManagedEngineState state) : SpottingService.SpottingServiceBase
{
    public override Task<GetSpotContextResponse> GetSpotContext(GetSpotContextRequest request, ServerCallContext context)
    {
        var selected = SpotSelection.Validate(request.Spot);
        var (history, session, configured) = state.SpotHistory(selected.Callsign);
        return Task.FromResult(SpotSelection.Context(monitor, selected, history, session,
            monitor.TuningEnabled && configured, DateTimeOffset.UtcNow));
    }

    public override async Task<TuneSpotResponse> TuneSpot(TuneSpotRequest request, ServerCallContext context)
    {
        var selected = SpotSelection.Validate(request.Spot);
        if (!monitor.TuningEnabled)
        {
            throw new RpcException(new Status(StatusCode.FailedPrecondition, "Spot tuning disabled."));
        }
        if (!monitor.TryBeginTune())
        {
            throw new RpcException(new Status(StatusCode.Aborted, "Another tune is in progress."));
        }
        try
        {
            var rig = state.TuneMonitor() ?? throw new RpcException(new Status(StatusCode.FailedPrecondition, "Rig control is disabled."));
            var target = SpotSelection.Context(monitor, selected, [], null, true, DateTimeOffset.UtcNow);
            if (!target.Current || selected.Band == Band.Unspecified)
            {
                throw new RpcException(new Status(StatusCode.FailedPrecondition, "The spot expired, changed, or is outside a supported band."));
            }
            await rig.TuneAsync(selected.FrequencyHz, target.RadioMode, context.CancellationToken);
            return new TuneSpotResponse { FrequencyHz = selected.FrequencyHz, RadioMode = target.RadioMode };
        }
        catch (RigControlException error) when (error.Kind == RigControlErrorKind.Disabled)
        {
            throw new RpcException(new Status(StatusCode.FailedPrecondition, "Rig control is disabled."));
        }
        catch (RigControlException)
        {
            throw new RpcException(new Status(StatusCode.Unavailable, "Tune failed. Check transmit, split, frequency and mode."));
        }
        finally
        {
            monitor.EndTune();
        }
    }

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
