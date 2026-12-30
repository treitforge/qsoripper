using System.Net.Sockets;
using System.Text;
using QsoRipper.Domain;

namespace QsoRipper.Engine.RigControl;

public sealed partial class RigctldProvider
{
    private const string FailedTune = "Check the radio frequency and mode.";

    public async Task TuneAsync(ulong frequencyHz, string mode, CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(mode);
        if (BandMapping.FrequencyHzToBand(frequencyHz) == Band.Unspecified ||
            mode is not ("" or "CW" or "CWR" or "FM" or "AM" or "USB" or "LSB" or "RTTY"))
        {
            throw new RigControlException("Invalid tuning parameters.", RigControlErrorKind.Parse);
        }
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        deadline.CancelAfter(_readTimeout < TimeSpan.FromSeconds(4) ? _readTimeout : TimeSpan.FromSeconds(4));
        var ct = deadline.Token;
        try
        {
            // Never replay a command after losing its acknowledgment.
            using var client = new TcpClient();
            await client.ConnectAsync(_host, _port, ct).ConfigureAwait(false);
            var stream = client.GetStream();
            await CommandAsync(stream, "t\n", "0", ct).ConfigureAwait(false);
            await CommandAsync(stream, "s\n", "0", ct).ConfigureAwait(false);
            string vfo = await ReplyAsync(stream, ct).ConfigureAwait(false);
            if (vfo.Length == 0 || vfo.StartsWith("RPRT", StringComparison.Ordinal))
            {
                throw new RigControlException(FailedTune, RigControlErrorKind.Parse);
            }
            await CommandAsync(stream, FormattableString.Invariant($"F {frequencyHz}\n"), "RPRT 0", ct).ConfigureAwait(false);
            if (mode.Length != 0)
            {
                await CommandAsync(stream, $"M {mode} 0\n", "RPRT 0", ct).ConfigureAwait(false);
            }
        }
        catch (OperationCanceledException ex) when (!cancellationToken.IsCancellationRequested)
        {
            throw new RigControlException(FailedTune, RigControlErrorKind.Timeout, ex);
        }
        catch (Exception ex) when (ex is IOException or SocketException or ArgumentException)
        {
            throw new RigControlException(FailedTune, RigControlErrorKind.Transport, ex);
        }
    }

    private static async Task CommandAsync(NetworkStream stream, string command, string expected, CancellationToken ct)
    {
        await stream.WriteAsync(Encoding.ASCII.GetBytes(command), ct).ConfigureAwait(false);
        if (await ReplyAsync(stream, ct).ConfigureAwait(false) != expected)
        {
            throw new RigControlException(FailedTune, RigControlErrorKind.Parse);
        }
    }

    private static async Task<string> ReplyAsync(NetworkStream stream, CancellationToken ct)
    {
        var data = new byte[96];
        for (int i = 0; i < data.Length; i++)
        {
            await stream.ReadExactlyAsync(data.AsMemory(i, 1), ct).ConfigureAwait(false);
            if (data[i] == '\n')
            {
                return Encoding.ASCII.GetString(data, 0, i).Trim();
            }
        }
        throw new RigControlException(FailedTune, RigControlErrorKind.Parse);
    }
}
