using System.Diagnostics;
using System.Net;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using Grpc.Net.Client;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Hosting;
using Microsoft.AspNetCore.Hosting.Server;
using Microsoft.AspNetCore.Hosting.Server.Features;
using Microsoft.AspNetCore.Server.Kestrel.Core;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Logging;
using QsoRipper.Domain;
using QsoRipper.Engine.DotNet;
using QsoRipper.Engine.Storage.Memory;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class LargeListStreamingTests
{
    [Fact]
    public async Task LargeListStreamsOverHttp2()
    {
        const int count = 20_000;
        var storage = new MemoryStorage();
        for (int index = 0; index < count; index++)
        {
            await storage.Logbook.InsertQsoAsync(new QsoRecord
            {
                LocalId = $"fixture-{index}",
                StationCallsign = "N0CALL",
                WorkedCallsign = "W1AW",
                Band = Band._20M,
                Mode = Mode.Ssb,
                UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UnixEpoch.AddMinutes(index)),
            });
        }

        var testDirectory = Path.Combine(Path.GetTempPath(), $"qsoripper-stream-test-{Guid.NewGuid():N}");
        Directory.CreateDirectory(testDirectory);
        var config = Path.Combine(testDirectory, "config.toml");
        var state = new ManagedEngineState(config, storage);
        var builder = WebApplication.CreateBuilder(new WebApplicationOptions { ContentRootPath = testDirectory, EnvironmentName = "Testing" });
        builder.Logging.ClearProviders();
        builder.WebHost.ConfigureKestrel(options => options.Listen(IPAddress.Loopback, 0, listen => listen.Protocols = HttpProtocols.Http2));
        builder.Services.AddGrpc();
        builder.Services.AddSingleton(state);
        await using var app = builder.Build();
        app.MapGrpcService<ManagedLogbookGrpcService>();
        await app.StartAsync();

        var address = Assert.Single(app.Services.GetRequiredService<IServer>().Features.Get<IServerAddressesFeature>()!.Addresses);
        using var channel = GrpcChannel.ForAddress(address);
        var method = new Method<ListQsosRequest, ListQsosResponse>(
            MethodType.ServerStreaming,
            "qsoripper.services.LogbookService",
            "ListQsos",
            Marshallers.Create<ListQsosRequest>(message => message.ToByteArray(), ListQsosRequest.Parser.ParseFrom),
            Marshallers.Create<ListQsosResponse>(message => message.ToByteArray(), ListQsosResponse.Parser.ParseFrom));
        using var call = channel.CreateCallInvoker().AsyncServerStreamingCall(method, null, new CallOptions(), new ListQsosRequest());
        int received = 0;
        while (await call.ResponseStream.MoveNext(CancellationToken.None))
        {
            received++;
        }
        Assert.Equal(count, received);

        var rustClient = Environment.GetEnvironmentVariable("QSORIPPER_TEST_RUST_LIST_CLIENT");
        if (!string.IsNullOrEmpty(rustClient))
        {
            await CheckRustClientAsync(rustClient, address, 0, 0, count);
            await CheckRustClientAsync(rustClient, address, 1000, 500, 500);
        }
    }

    private static async Task CheckRustClientAsync(string client, string address, int delayMicros, int limit, int expectedCount)
    {
        var start = new ProcessStartInfo(client) { RedirectStandardOutput = true, RedirectStandardError = true };
        start.ArgumentList.Add(address);
        start.ArgumentList.Add(delayMicros.ToString(System.Globalization.CultureInfo.InvariantCulture));
        start.ArgumentList.Add(limit.ToString(System.Globalization.CultureInfo.InvariantCulture));
        using var process = Process.Start(start) ?? throw new InvalidOperationException("Could not start test client.");
        var output = await process.StandardOutput.ReadToEndAsync();
        var error = await process.StandardError.ReadToEndAsync();
        await process.WaitForExitAsync();
        Assert.True(process.ExitCode == 0, error);
        Assert.Contains($"ok count={expectedCount} ", output, StringComparison.Ordinal);
    }
}
