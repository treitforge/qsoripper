using System.Globalization;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;
using QsoRipper.Domain;

namespace QsoRipper.Engine.DotNet;

internal sealed class SpotProviders(SpotMonitor monitor, Func<string, string?> read) : BackgroundService
{
    private string? Setting(string key) => read($"QSORIPPER_SPOTTING_{key}") ?? read($"SPOTTING_{key}");
    private bool Enabled(string name) => Setting($"{name}_ENABLED") is { } value &&
        (value == "1" || string.Equals(value, "true", StringComparison.OrdinalIgnoreCase));

    protected override Task ExecuteAsync(CancellationToken stoppingToken) =>
        Task.WhenAll(
            PollAsync(SpotSource.Pota, "POTA", new Uri("https://api.pota.app/spot/activator"), stoppingToken),
            PollAsync(SpotSource.Sota, "SOTA", new Uri("https://api2.sota.org.uk/api/spots/100/all/all"), stoppingToken),
            PollAsync(SpotSource.DxWeb, Enabled("DX_WEB") ? "DX_WEB" : "DXWATCH",
                new Uri("https://www.spottedham.com/api/v1/spots?source=cluster&limit=200"), stoppingToken),
            ClusterAsync(stoppingToken));

    private async Task PollAsync(SpotSource source, string name, Uri url, CancellationToken ct)
    {
        if (!Enabled(name))
        {
            return;
        }
        monitor.Status(source, SpotFeedStatus.Connecting);
        string? path = Setting($"{name}_FILE");
        int seconds = int.TryParse(Setting($"{name}_POLL_INTERVAL_SECONDS"), NumberStyles.None, CultureInfo.InvariantCulture, out int value)
            ? Math.Clamp(value, path is null ? 30 : 1, 3600) : 60;
        while (!ct.IsCancellationRequested)
        {
            try
            {
                var data = await SpotFeed.LoadAsync(url, path, ct);
                monitor.Publish(source, SpotParser.ReadFeed(source, data, DateTimeOffset.UtcNow));
            }
            catch (Exception error) when (error is HttpRequestException or JsonException or OperationCanceledException or IOException
                or InvalidDataException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
            {
                monitor.Status(source, SpotFeedStatus.Error, error is JsonException or InvalidDataException ? "Invalid spot feed" : "Spot feed unavailable");
            }
            await Task.Delay(TimeSpan.FromSeconds(seconds), ct);
        }
    }

    private async Task ClusterAsync(CancellationToken ct)
    {
        if (!Enabled("DX_CLUSTER"))
        {
            return;
        }
        var host = Setting("DX_CLUSTER_ADDRESS") ?? "";
        var call = Setting("DX_CLUSTER_CALLSIGN")?.Trim().ToUpperInvariant() ?? "";
        if (!ushort.TryParse(Setting("DX_CLUSTER_PORT") ?? "7300", NumberStyles.None, CultureInfo.InvariantCulture, out ushort port) ||
            port == 0 || string.IsNullOrWhiteSpace(host) || host.Length > 253 || !SpotParser.ValidCall(call))
        {
            monitor.Status(SpotSource.DxCluster, SpotFeedStatus.Error, "Check cluster address, port and callsign.");
            return;
        }
        int delay = 1;
        while (!ct.IsCancellationRequested)
        {
            monitor.Status(SpotSource.DxCluster, SpotFeedStatus.Connecting);
            var start = Environment.TickCount64;
            try
            {
                await SessionAsync(host, port, call, ct);
                monitor.Status(SpotSource.DxCluster, SpotFeedStatus.Disconnected, "Cluster disconnected");
            }
            catch (Exception ex) when (ex is SocketException or OperationCanceledException or IOException or ArgumentException or InvalidDataException)
            {
                monitor.Status(SpotSource.DxCluster, SpotFeedStatus.Disconnected, "Cluster connection lost. Retrying.");
            }
            if (Environment.TickCount64 - start >= 60_000)
            {
                delay = 1;
            }
            await Task.Delay(TimeSpan.FromSeconds(delay), ct);
            delay = Math.Min(delay * 2, 60);
        }
    }

    private async Task SessionAsync(string host, int port, string call, CancellationToken ct)
    {
        using var client = new TcpClient();
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(ct);
        deadline.CancelAfter(TimeSpan.FromSeconds(6));
        await client.ConnectAsync(host, port, deadline.Token);
        var stream = client.GetStream();
        await stream.WriteAsync(Encoding.ASCII.GetBytes($"{call}\r\n"), deadline.Token);
        monitor.Status(SpotSource.DxCluster, SpotFeedStatus.Connected);
        var data = new byte[2048];
        var line = new byte[4096];
        int length = 0, iac = 0;
        while (!ct.IsCancellationRequested)
        {
            deadline.CancelAfter(TimeSpan.FromMinutes(5));
            int count = await stream.ReadAsync(data, deadline.Token);
            if (count == 0)
            {
                return;
            }
            for (int i = 0; i < count; i++)
            {
                byte b = data[i];
                if (iac == 255)
                {
                    iac = b is >= 251 and <= 254 ? b : 0;
                }
                else if (iac != 0)
                {
                    if (iac is 251 or 253)
                    {
                        deadline.CancelAfter(TimeSpan.FromSeconds(4));
                        await stream.WriteAsync(new byte[] { 255, iac == 251 ? (byte)254 : (byte)252, b }, deadline.Token);
                    }
                    iac = 0;
                }
                else if (b == 255)
                {
                    iac = b;
                }
                else if (b is 10 or 13)
                {
                    if (SpotParser.Cluster(Encoding.UTF8.GetString(line, 0, length), DateTimeOffset.UtcNow) is { } spot)
                    {
                        monitor.Publish(SpotSource.DxCluster, [spot]);
                    }
                    length = 0;
                }
                else if (length >= line.Length)
                {
                    throw new InvalidDataException();
                }
                else
                {
                    line[length++] = b;
                }
            }
        }
    }
}
