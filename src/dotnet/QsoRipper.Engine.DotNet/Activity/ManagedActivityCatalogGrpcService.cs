using System.Diagnostics.CodeAnalysis;
using System.Text;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet;

[SuppressMessage("Performance", "CA1812:Avoid uninstantiated internal classes", Justification = "Activated by ASP.NET Core gRPC.")]
internal sealed class ManagedActivityCatalogGrpcService(ManagedEngineState state, ActivityCatalog catalog)
    : ActivityCatalogService.ActivityCatalogServiceBase
{
    private static RpcException Error(StatusCode code, string text) => new(new Status(code, text));

    private ActivityCache Cache(ActivityProgram program) => program switch
    {
        ActivityProgram.Pota => catalog.Parks,
        ActivityProgram.Sota => catalog.Summits,
        _ => throw Error(StatusCode.InvalidArgument, "Select POTA or SOTA."),
    };

    private static int Limit(uint value) => value switch
    {
        0 => 20,
        <= 100 => (int)value,
        _ => throw Error(StatusCode.InvalidArgument, "The result limit cannot exceed 100."),
    };

    private async Task<ActivityLocation?> Lookup(ActivityProgram program, string reference)
    {
        var cache = Cache(program);
        var key = reference.AsSpan().Trim(" \t\r\n\f").ToString();
        if (reference.Length > 64 || !ActivityProvider.ValidReference(program, key))
        {
            throw Error(StatusCode.InvalidArgument, "Invalid activity reference.");
        }
        return (await cache.IndexAsync())?.Lookup(key.ToUpperInvariant());
    }

    private async Task<List<T>> Query<T>(ActivityProgram program, Func<ActivityIndex, List<T>> search)
    {
        if (await Cache(program).IndexAsync() is not { } index)
        {
            return [];
        }
        if (!await catalog.Queries.WaitAsync(0))
        {
            throw Error(StatusCode.ResourceExhausted, "The activity catalog is busy.");
        }
        try
        {
            return search(index);
        }
        finally
        {
            catalog.Queries.Release();
        }
    }

    public override async Task<GetActivityCatalogStatusResponse> GetActivityCatalogStatus(
        GetActivityCatalogStatusRequest request, ServerCallContext context) =>
        new() { Status = await Cache(request.Program).StatusAsync() };

    public override async Task<RefreshActivityCatalogResponse> RefreshActivityCatalog(
        RefreshActivityCatalogRequest request, ServerCallContext context) =>
        new() { Status = await Cache(request.Program).RefreshAsync() };

    public override async Task<LookupActivityResponse> LookupActivity(LookupActivityRequest request, ServerCallContext context) =>
        new() { Location = await Lookup(request.Program, request.Reference) };

    public override async Task<SearchActivitiesResponse> SearchActivities(SearchActivitiesRequest request, ServerCallContext context)
    {
        int count = Limit(request.Limit);
        if (Encoding.UTF8.GetByteCount(request.Query) > 128 || string.IsNullOrWhiteSpace(request.Query) || request.Query.Any(char.IsControl))
        {
            throw Error(StatusCode.InvalidArgument, "Use 1 to 128 bytes of search text.");
        }
        var response = new SearchActivitiesResponse();
        response.Locations.AddRange(await Query(request.Program, index => index.Search(request.Query.Trim(), count)));
        return response;
    }

    private GeoPoint StationOrigin()
    {
        var profile = state.GetActiveStationContext().EffectiveActiveProfile;
        if (profile is { HasLatitude: true, HasLongitude: true })
        {
            return new GeoPoint { Latitude = profile.Latitude, Longitude = profile.Longitude };
        }
        try
        {
            return Geodesy.MaidenheadToGeoPoint(profile?.Grid ?? "");
        }
        catch (ArgumentException)
        {
            throw Error(StatusCode.FailedPrecondition, "Specify an origin or a station location.");
        }
    }

    public override async Task<NearbyActivitiesResponse> NearbyActivities(NearbyActivitiesRequest request, ServerCallContext context)
    {
        int count = Limit(request.Limit);
        double radius = request.HasRadiusKm ? request.RadiusKm : 100;
        if (radius is not (> 0 and <= 1000))
        {
            throw Error(StatusCode.InvalidArgument, "The radius must be positive and at most 1000 km.");
        }
        var origin = request.Origin ?? StationOrigin();
        try
        {
            Geodesy.ValidatePoint(origin, "origin");
        }
        catch (ArgumentException)
        {
            throw Error(StatusCode.InvalidArgument, "Invalid origin coordinates.");
        }
        var response = new NearbyActivitiesResponse();
        response.Results.AddRange(await Query(request.Program, index => index.Nearby(origin, radius, count)));
        return response;
    }

    public override async Task<SelectActivityLocationResponse> SelectActivityLocation(
        SelectActivityLocationRequest request, ServerCallContext context)
    {
        var site = await Lookup(request.Program, request.Reference)
            ?? throw Error(StatusCode.NotFound, "No matching activity in the local catalog.");
        if (site.Coordinates is null)
        {
            throw Error(StatusCode.FailedPrecondition, "The activity has no valid coordinates.");
        }
        return new() { Context = SelectSite(site) };
    }

    public override Task<ClearActivityLocationResponse> ClearActivityLocation(
        ClearActivityLocationRequest request, ServerCallContext context) =>
        Task.FromResult(new ClearActivityLocationResponse { Context = SelectSite(null) });

    private ActiveStationContext SelectSite(ActivityLocation? site)
    {
        try
        { return state.SelectActivity(site); }
        catch (InvalidOperationException error) { throw Error(StatusCode.FailedPrecondition, error.Message); }
    }
}
