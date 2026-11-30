using System.Diagnostics.CodeAnalysis;
using System.Net;
using System.Net.Sockets;
using QsoRipper.Domain;

namespace QsoRipper.Engine.RigControl.Tests;

public sealed class RigctldProviderTests
{
    [Theory]
    [InlineData("0", 0)]
    [InlineData("20", 20)]
    [InlineData("50.125", 50.125)]
    [SuppressMessage("Reliability", "CA2025", Justification = "The loopback server task is awaited before the listener leaves scope.")]
    public async Task GetSnapshotReadsSplitTxStateAndCatHubWatts(string powerReply, double watts)
    {
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        var endpoint = (IPEndPoint)listener.LocalEndpoint;
        var server = ServeAsync(listener,
            ("f", "14074000\n"),
            ("m", "USB\n2400\n"),
            ("s", "1\nVFOB\n"),
            ("i", "14250000\n"),
            ("x", "CW\n500\n"),
            ("l TX_POWER_WATTS", powerReply + "\n"));
        var provider = new RigctldProvider(
            endpoint.Address.ToString(),
            endpoint.Port,
            TimeSpan.FromSeconds(2));

        var snapshot = provider.GetSnapshot();
        await server;

        Assert.Equal(14_250_000ul, snapshot.FrequencyHz);
        Assert.Equal(Band._20M, snapshot.Band);
        Assert.Equal(Mode.Cw, snapshot.Mode);
        Assert.Equal(14_074_000ul, snapshot.FrequencyRxHz);
        Assert.Equal(Band._20M, snapshot.BandRx);
        Assert.True(snapshot.HasTxPowerWatts);
        Assert.Equal(watts, snapshot.TxPowerWatts);
    }

    [Theory]
    [InlineData("RPRT -1")]
    [InlineData("RPRT -11")]
    [InlineData("unknown")]
    [InlineData("-1")]
    [InlineData("NaN")]
    [InlineData("Infinity")]
    [SuppressMessage("Reliability", "CA2025", Justification = "The loopback server task is awaited before the listener leaves scope.")]
    public async Task GetSnapshotOmitsUnavailableOrInvalidWatts(string powerReply)
    {
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        var endpoint = (IPEndPoint)listener.LocalEndpoint;
        var server = ServeAsync(listener,
            ("f", "7074000\n"),
            ("m", "USB\n2400\n"),
            ("s", "RPRT -11\n"),
            ("l TX_POWER_WATTS", powerReply + "\n"));
        var provider = new RigctldProvider(
            endpoint.Address.ToString(),
            endpoint.Port,
            TimeSpan.FromSeconds(2));

        var snapshot = provider.GetSnapshot();
        await server;

        Assert.Equal(7_074_000ul, snapshot.FrequencyHz);
        Assert.Equal(RigConnectionStatus.Connected, snapshot.Status);
        Assert.False(snapshot.HasFrequencyRxHz);
        Assert.False(snapshot.HasTxPowerWatts);
    }

    [Fact]
    [SuppressMessage("Reliability", "CA2025", Justification = "The loopback server tasks are awaited before the listener leaves scope.")]
    public async Task GetSnapshotReadsWattsWhenTheyBecomeAvailable()
    {
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        var endpoint = (IPEndPoint)listener.LocalEndpoint;
        var provider = new RigctldProvider(
            endpoint.Address.ToString(),
            endpoint.Port,
            TimeSpan.FromSeconds(2));

        var unavailable = ServeAsync(listener,
            ("f", "7074000\n"),
            ("m", "USB\n2400\n"),
            ("s", "0\nVFOA\n"),
            ("l TX_POWER_WATTS", "RPRT -11\n"));
        var first = provider.GetSnapshot();
        await unavailable;

        var available = ServeAsync(listener,
            ("f", "7074000\n"),
            ("m", "USB\n2400\n"),
            ("s", "0\nVFOA\n"),
            ("l TX_POWER_WATTS", "20\n"));
        var second = provider.GetSnapshot();
        await available;

        Assert.False(first.HasTxPowerWatts);
        Assert.True(second.HasTxPowerWatts);
        Assert.Equal(20, second.TxPowerWatts);
    }

    private static async Task ServeAsync(
        TcpListener listener,
        params (string Command, string Response)[] exchanges)
    {
        using var client = await listener.AcceptTcpClientAsync();
        await using var stream = client.GetStream();
        using var reader = new StreamReader(stream, leaveOpen: true);
        await using var writer = new StreamWriter(stream, leaveOpen: true)
        {
            AutoFlush = true,
            NewLine = "\n",
        };

        foreach (var (command, response) in exchanges)
        {
            Assert.Equal(command, await reader.ReadLineAsync());
            await writer.WriteAsync(response);
        }

        Assert.Null(await reader.ReadLineAsync());
    }
}
