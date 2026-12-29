using System.Diagnostics.CodeAnalysis;
using Google.Protobuf;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet;

[SuppressMessage("Performance", "CA1812:Avoid uninstantiated internal classes", Justification = "Activated by ASP.NET Core gRPC.")]
internal sealed class ManagedActivationGrpcService(ManagedEngineState state, ActivityCatalog catalog)
    : ActivationService.ActivationServiceBase
{
    private static RpcException Error(StatusCode code, string message) => new(new Status(code, message));

    private static T Execute<T>(Func<T> action)
    {
        try
        { return action(); }
        catch (ArgumentException error) { throw Error(StatusCode.InvalidArgument, error.Message); }
        catch (ActivationConflictException error) { throw Error(StatusCode.AlreadyExists, error.Message); }
        catch (ActivationChangedException error) { throw Error(StatusCode.Aborted, error.Message); }
        catch (KeyNotFoundException) { throw Error(StatusCode.NotFound, "Activation or QSO not found."); }
        catch (NoActiveStationProfileException) { throw Error(StatusCode.FailedPrecondition, "Select a station profile first."); }
        catch (InvalidOperationException error) { throw Error(StatusCode.FailedPrecondition, error.Message); }
        catch (Exception error) when (error is not OutOfMemoryException)
        {
            throw Error(StatusCode.Internal, "Cannot access activation storage.");
        }
    }

    private static int Page(uint limit, uint offset)
    {
        if (limit > 500 || offset > int.MaxValue)
        {
            throw Error(StatusCode.InvalidArgument, "Use a limit at most 500 and a 32-bit signed offset.");
        }
        return limit == 0 ? 100 : (int)limit;
    }

    public override async Task<StartActivationResponse> StartActivation(StartActivationRequest request, ServerCallContext context)
    {
        var normalized = Execute(() => ActivationRules.Normalize(request));
        var cache = normalized.Program == ActivityProgram.Pota ? catalog.Parks : catalog.Summits;
        var site = (await cache.IndexAsync())?.Lookup(normalized.References[0]);
        return new() { Session = Execute(() => state.StartActivation(normalized, site)) };
    }

    public override Task<StopActivationResponse> StopActivation(StopActivationRequest request, ServerCallContext context) =>
        Task.FromResult(new StopActivationResponse
        {
            Session = Execute(() => state.TransitionActivation(request.SessionId, request.ExpectedRevision, resume: false)),
        });

    public override Task<ResumeActivationResponse> ResumeActivation(ResumeActivationRequest request, ServerCallContext context) =>
        Task.FromResult(new ResumeActivationResponse
        {
            Session = Execute(() => state.TransitionActivation(request.SessionId, request.ExpectedRevision, resume: true)),
        });

    public override Task<GetActiveActivationResponse> GetActiveActivation(GetActiveActivationRequest request, ServerCallContext context) =>
        Task.FromResult(new GetActiveActivationResponse { Session = Execute(state.GetActiveActivation) });

    public override Task<GetActivationResponse> GetActivation(GetActivationRequest request, ServerCallContext context) =>
        Task.FromResult(new GetActivationResponse { Session = Execute(() => state.GetActivation(request.SessionId)) });

    public override Task<ListActivationsResponse> ListActivations(ListActivationsRequest request, ServerCallContext context)
    {
        var limit = Page(request.Limit, request.Offset);
        var sessions = Execute(() => state.ListActivations(limit, (int)request.Offset));
        return Task.FromResult(new ListActivationsResponse { Sessions = { sessions } });
    }

    public override Task<SetQsoActivationResponse> SetQsoActivation(SetQsoActivationRequest request, ServerCallContext context) =>
        Task.FromResult(new SetQsoActivationResponse { Qso = Execute(() => state.SetQsoActivation(request)) });

    public override async Task ListActivationQsos(ListActivationQsosRequest request,
        IServerStreamWriter<ListActivationQsosResponse> responseStream, ServerCallContext context)
    {
        var limit = Page(request.Limit, request.Offset);
        var qsos = Execute(() => state.ActivationQsos(request.SessionId, limit, (int)request.Offset, request.IncludeDeleted));
        foreach (var qso in qsos)
        {
            await responseStream.WriteAsync(new ListActivationQsosResponse { Qso = qso });
        }
    }

    public override async Task ExportActivationAdif(ExportActivationAdifRequest request,
        IServerStreamWriter<ExportActivationAdifResponse> responseStream, ServerCallContext context)
    {
        var qsos = Execute(() => state.ActivationQsos(request.SessionId, null, 0, includeDeleted: false));
        var payload = ManagedAdifCodec.SerializeAdiQsos(qsos, request.IncludeHeader);
        for (var offset = 0; offset < payload.Length; offset += ManagedAdifCodec.ChunkSize)
        {
            var count = Math.Min(ManagedAdifCodec.ChunkSize, payload.Length - offset);
            await responseStream.WriteAsync(new ExportActivationAdifResponse
            {
                Chunk = new AdifChunk { Data = ByteString.CopyFrom(payload, offset, count) },
            });
        }
    }
}
