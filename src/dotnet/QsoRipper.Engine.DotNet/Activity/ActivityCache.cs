using System.Net;
using System.Security.Cryptography;
using Google.Protobuf;
using Microsoft.VisualBasic.FileIO;
using QsoRipper.Domain;

namespace QsoRipper.Engine.DotNet;

/// <summary>One immutable catalog per program. I/O and parsing run outside the station and logbook lock.</summary>
internal sealed class ActivityCache
{
    private const int MaxBytes = 64 * 1024 * 1024;
    private const string Corrupt = "The activity cache is unreadable. Refresh the catalog.";
    private const string Unavailable = "The activity source is unavailable.";
    private const string TooLarge = "The activity catalog exceeds the size limit.";
    private const string WriteFailed = "The engine could not save the activity cache.";
    private static readonly HttpClient Client = new(new SocketsHttpHandler
    {
        AllowAutoRedirect = false,
        UseCookies = false,
        PooledConnectionLifetime = TimeSpan.FromMinutes(5),
    });

    private sealed record State(ActivityIndex? Index, string? Error);
    private readonly ActivityProgram _program;
    private readonly string _path;
    private readonly string? _file;
    private readonly string _source;
    private readonly TimeProvider _clock;
    private readonly Lazy<Task> _load;
    private volatile State _state = new(null, null);
    private int _refreshing;

    internal ActivityCache(ActivityProgram program, string directory, string? file, TimeProvider? clock = null)
    {
        _program = program;
        _file = string.IsNullOrEmpty(file) ? null : file;
        _clock = clock ?? TimeProvider.System;
        _path = Path.Combine(directory, program == ActivityProgram.Pota ? "pota-v1.pb" : "sota-v1.pb");
        _source = (program, _file is not null) switch
        {
            (ActivityProgram.Pota, true) => "POTA CSV",
            (ActivityProgram.Pota, false) => "https://pota.app/all_parks_ext.csv",
            (_, true) => "SOTA CSV",
            (_, false) => "https://storage.sota.org.uk/summitslist.csv",
        };
        _load = new Lazy<Task>(() => Task.Run(Load));
    }

    private static async Task<byte[]> ReadBoundedAsync(Stream input, CancellationToken token)
    {
        if (input.CanSeek && input.Length > MaxBytes)
        {
            throw new InvalidDataException(TooLarge);
        }
        using var bytes = new MemoryStream(input.CanSeek ? checked((int)input.Length) : 0);
        var buffer = new byte[65536];
        int count;
        while ((count = await input.ReadAsync(buffer, token)) > 0)
        {
            if (bytes.Length + count > MaxBytes)
            {
                throw new InvalidDataException(TooLarge);
            }
            bytes.Write(buffer, 0, count);
        }
        return bytes.ToArray();
    }

    private static async Task<byte[]> ReadFileAsync(string path, CancellationToken token)
    {
        await using var input = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete, 65536, true);
        return await ReadBoundedAsync(input, token);
    }

    private async Task<byte[]> FetchAsync()
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(60));
        if (_file is not null)
        {
            return await ReadFileAsync(_file, timeout.Token);
        }
        using var request = new HttpRequestMessage(HttpMethod.Get, _source);
        request.Headers.UserAgent.ParseAdd("QsoRipper/1.0");
        using var response = await Client.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, timeout.Token);
        if (response.StatusCode != HttpStatusCode.OK)
        {
            throw new HttpRequestException(Unavailable);
        }
        if (response.Content.Headers.ContentLength > MaxBytes)
        {
            throw new InvalidDataException(TooLarge);
        }
        await using var stream = await response.Content.ReadAsStreamAsync(timeout.Token);
        return await ReadBoundedAsync(stream, timeout.Token);
    }

    private static bool IsFileError(Exception error) =>
        error is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException or InvalidDataException;

    private async Task Load()
    {
        try
        {
            byte[] bytes = await ReadFileAsync(_path, CancellationToken.None);
            if (bytes.Length < 32 || !SHA256.HashData(bytes.AsSpan(32)).AsSpan().SequenceEqual(bytes.AsSpan(0, 32)))
            {
                throw new InvalidDataException(Corrupt);
            }
            var snapshot = ActivityCatalogSnapshot.Parser.ParseFrom(bytes, 32, bytes.Length - 32);
            if (snapshot.Program != _program || snapshot.RefreshedAt is null || snapshot.Source.Length == 0
                || snapshot.SourceVersion.Length != 64 || snapshot.Locations.Count is 0 or > ActivityProvider.MaxRows)
            {
                throw new InvalidDataException(Corrupt);
            }
            _ = snapshot.RefreshedAt.ToDateTimeOffset();
            string previous = "";
            foreach (var site in snapshot.Locations)
            {
                if (site.Program != _program || !ActivityProvider.ValidReference(_program, site.Reference)
                    || string.CompareOrdinal(previous, site.Reference) >= 0 || (site.Coordinates is not null && site.Grid.Length == 0))
                {
                    throw new InvalidDataException(Corrupt);
                }
                if (site.Coordinates is not null)
                {
                    Geodesy.ValidatePoint(site.Coordinates, "activity");
                }
                previous = site.Reference;
            }
            _state = new(new ActivityIndex(snapshot), null);
        }
        catch (Exception e) when (e is FileNotFoundException or DirectoryNotFoundException)
        {
            // No refresh has completed on this host.
        }
        catch (Exception e) when (IsFileError(e) || e is InvalidOperationException)
        {
            _state = new(null, Corrupt);
        }
    }

    private void Persist(ActivityCatalogSnapshot snapshot)
    {
        if (snapshot.CalculateSize() > MaxBytes - 32)
        {
            throw new InvalidDataException(TooLarge);
        }
        Directory.CreateDirectory(Path.GetDirectoryName(_path)!);
        byte[] bytes = snapshot.ToByteArray();
        var temp = _path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            using (var stream = new FileStream(temp, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                stream.Write(SHA256.HashData(bytes));
                stream.Write(bytes);
                stream.Flush(flushToDisk: true);
            }
            File.Move(temp, _path, overwrite: true);
        }
        finally
        {
            File.Delete(temp);
        }
    }

    internal async Task<ActivityIndex?> IndexAsync()
    {
        await _load.Value;
        return _state.Index;
    }

    internal async Task<ActivityCatalogStatus> StatusAsync()
    {
        await _load.Value;
        var state = _state;
        var snapshot = state.Index?.Snapshot;
        var at = snapshot?.RefreshedAt.ToDateTimeOffset();
        var now = _clock.GetUtcNow();
        var result = new ActivityCatalogStatus
        {
            Program = _program,
            Source = snapshot?.Source ?? _source,
            SourceVersion = snapshot?.SourceVersion ?? "",
            LastSuccess = snapshot?.RefreshedAt.Clone(),
            LocationCount = (uint)(snapshot?.Locations.Count ?? 0),
            Stale = at is null || at > now || now - at >= TimeSpan.FromDays(7),
            Refreshing = Volatile.Read(ref _refreshing) != 0,
        };
        if (state.Error is not null)
        {
            result.LastError = state.Error;
        }
        return result;
    }

    internal async Task<ActivityCatalogStatus> RefreshAsync()
    {
        await _load.Value;
        if (Interlocked.CompareExchange(ref _refreshing, 1, 0) == 0)
        {
            var failure = Unavailable;
            try
            {
                var bytes = await FetchAsync();
                failure = ActivityProvider.Invalid;
                var snapshot = await Task.Run(() => ActivityProvider.Parse(_program, _source, bytes, _clock.GetUtcNow()));
                failure = WriteFailed;
                Persist(snapshot);
                _state = new(new ActivityIndex(snapshot), null);
            }
            catch (Exception e) when (IsFileError(e) || e is HttpRequestException or OperationCanceledException
                or MalformedLineException or FormatException)
            {
                _state = _state with { Error = e is InvalidDataException { Message: TooLarge } ? TooLarge : failure };
            }
            finally
            {
                Volatile.Write(ref _refreshing, 0);
            }
        }
        return await StatusAsync();
    }
}
