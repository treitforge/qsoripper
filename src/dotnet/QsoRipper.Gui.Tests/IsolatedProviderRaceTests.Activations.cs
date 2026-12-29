using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Services;
using Sessions = QsoRipper.Services.ActivationService.ActivationServiceClient;

namespace QsoRipper.Gui.Tests;

public sealed partial class IsolatedProviderRaceTests
{
    [IsolatedProviderRaceFact]
    public async Task RustAndDotnetShareOneActiveSessionAcrossConcurrentStarts()
    {
        EnsureOfflineContainer();
        var root = Path.Combine("/tmp/qsoripper-test-home", "activation-race-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        var db = Path.Combine(root, "logbook.db");
        var config = Path.Combine(root, "config.toml");
        var fakePort = ReservePort();
        await using var provider = new FakeQrz(fakePort);
        await WriteConfigAsync(config, fakePort);
        var rustPort = ReservePort();
        using var rust = StartEngine(true, rustPort, config, db, fakePort, root);
        using var left = GrpcChannel.ForAddress($"http://127.0.0.1:{rustPort}");
        await WaitUntilReady(left, config, db);
        var dotnetPort = ReservePort();
        using var dotnet = StartEngine(false, dotnetPort, config, db, fakePort, root);
        using var right = GrpcChannel.ForAddress($"http://127.0.0.1:{dotnetPort}");
        await WaitUntilReady(right, config, db);
        var first = new Sessions(left);
        var second = new Sessions(right);

        var attempts = await Task.WhenAll(TryStart(first, "US-0001"), TryStart(second, "US-0002"));
        var winner = Assert.Single(attempts.OfType<ActivationSession>());
        Assert.Equal(winner, (await first.GetActiveActivationAsync(new GetActiveActivationRequest())).Session);
        Assert.Equal(winner, (await second.GetActiveActivationAsync(new GetActiveActivationRequest())).Session);
        Assert.Equal(winner, Assert.Single((await first.ListActivationsAsync(new ListActivationsRequest())).Sessions));

        // Save from the process that lost the race. Neither engine has a local catalog here.
        var log = new LogbookService.LogbookServiceClient(attempts[0] is null ? left : right);
        var saved = await log.LogQsoAsync(new LogQsoRequest
        {
            Qso = new QsoRecord
            {
                WorkedCallsign = "W1AW/P",
                Band = Band._20M,
                Mode = Mode.Cw,
                UtcTimestamp = Timestamp.FromDateTime(DateTime.UnixEpoch.AddDays(20)),
            },
        });
        var row = (await log.GetQsoAsync(new GetQsoRequest { LocalId = saved.LocalId })).Qso;
        Assert.Equal(winner.SessionId, row.ActivationSessionId);
        Assert.Equal(winner.References, row.MyPotaRefs);
        Assert.False(row.StationSnapshot.HasGrid);

        var stop = new StopActivationRequest { SessionId = winner.SessionId, ExpectedRevision = winner.Revision };
        var closed = await Task.WhenAll(first.StopActivationAsync(stop).ResponseAsync, second.StopActivationAsync(stop).ResponseAsync);
        Assert.Equal(closed[0].Session, closed[1].Session);
        Assert.Equal(2UL, closed[0].Session.Revision);
        var retry = new StartActivationRequest
        {
            OperationId = Guid.NewGuid().ToString("D"),
            Program = ActivityProgram.Sota,
            References = { "W7O/CC-001" },
        };
        var visits = await Task.WhenAll(first.StartActivationAsync(retry).ResponseAsync, second.StartActivationAsync(retry).ResponseAsync);
        Assert.Equal(visits[0].Session, visits[1].Session);
        Assert.NotEqual(winner.SessionId, visits[0].Session.SessionId);
        Assert.Equal(2, (await second.ListActivationsAsync(new ListActivationsRequest())).Sessions.Count);
    }

    private static async Task<ActivationSession?> TryStart(Sessions client, string park)
    {
        try
        {
            return (await client.StartActivationAsync(new StartActivationRequest
            {
                OperationId = Guid.NewGuid().ToString("D"),
                Program = ActivityProgram.Pota,
                References = { park },
            })).Session;
        }
        catch (RpcException error) when (error.StatusCode == StatusCode.AlreadyExists)
        {
            return null;
        }
    }
}
