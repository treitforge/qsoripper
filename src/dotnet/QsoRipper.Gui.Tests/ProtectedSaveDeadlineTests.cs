using System.Net;
using System.Net.Http.Headers;
using Grpc.Core;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

public sealed class ProtectedSaveDeadlineTests
{
    [Fact]
    public async Task EachSaveRpcHasItsOwnDeadline()
    {
        using var handler = new TimeoutHandler();
        using var channel = GrpcChannel.ForAddress("http://localhost", new GrpcChannelOptions { HttpHandler = handler });
        using var engine = new EngineGrpcService(channel);
        var qso = new QsoRecord { LocalId = "id" };
        await CheckAsync(() => engine.GetLogbookIdentityAsync());
        await CheckAsync(() => engine.RestoreQsoAsync("id"));
        await CheckAsync(() => engine.LogQsoOnceAsync(new LogQsoOnceRequest { Qso = qso }));
        await CheckAsync(() => engine.MergeQsoUpdateAsync(qso, qso));
        await CheckAsync(() => engine.ResolveQsoUpdateAsync(qso, qso, qso, []));

        async Task CheckAsync(Func<Task> call)
        {
            handler.HasDeadline = false;
            var error = await Assert.ThrowsAsync<RpcException>(call);
            Assert.Equal(StatusCode.DeadlineExceeded, error.StatusCode);
            Assert.True(handler.HasDeadline);
        }
    }

    private sealed class TimeoutHandler : HttpMessageHandler
    {
        internal bool HasDeadline { get; set; }

        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            HasDeadline = request.Headers.Contains("grpc-timeout");
            var response = new HttpResponseMessage(HttpStatusCode.OK)
            {
                Version = HttpVersion.Version20,
                Content = new ByteArrayContent([]),
            };
            response.Content.Headers.ContentType = new MediaTypeHeaderValue("application/grpc");
            response.Headers.Add("grpc-status", "4");
            return Task.FromResult(response);
        }
    }
}
