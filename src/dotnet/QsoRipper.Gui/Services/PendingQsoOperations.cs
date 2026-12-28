using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Runtime.InteropServices;
using CommunityToolkit.Mvvm.ComponentModel;
using Google.Protobuf;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Gui.Services;

internal sealed class PendingQsoOperations
{
    private const int MaxPendingBytes = 1024 * 1024;
    private const UnixFileMode OtherAccess = UnixFileMode.GroupRead | UnixFileMode.GroupWrite | UnixFileMode.GroupExecute
        | UnixFileMode.OtherRead | UnixFileMode.OtherWrite | UnixFileMode.OtherExecute;
    private readonly IEngineClient _engine;
    private readonly string? _directory;
    private readonly HashSet<string> _preparing = new(StringComparer.OrdinalIgnoreCase);

    internal PendingQsoOperations(IEngineClient engine, string? directory = null)
    {
        _engine = engine;
        _directory = directory;
        if (directory is null)
        {
            return;
        }

        try
        {
            if (!ValidateDirectory(directory, allowMissing: true))
            {
                return;
            }
            var paths = Directory.EnumerateFiles(directory, "*.pending")
                .Concat(Directory.EnumerateFiles(directory, "*.rejected"));
            foreach (var path in paths.Order(StringComparer.Ordinal))
            {
                try
                {
                    ValidateFile(path);
                    using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
                    if (stream.Length > MaxPendingBytes)
                    {
                        throw new InvalidDataException("A pending QSO file is too large.");
                    }
                    using var bytes = new MemoryStream();
                    var buffer = new byte[8192];
                    int read;
                    while ((read = stream.Read(buffer, 0, Math.Min(buffer.Length, MaxPendingBytes + 1 - (int)bytes.Length))) > 0)
                    {
                        bytes.Write(buffer, 0, read);
                        if (bytes.Length > MaxPendingBytes)
                        {
                            throw new InvalidDataException("A pending QSO file is too large.");
                        }
                    }
                    var request = LogQsoOnceRequest.Parser.ParseFrom(bytes.ToArray());
                    var rejected = path.EndsWith(".rejected", StringComparison.Ordinal);
                    if (!Guid.TryParseExact(request.OperationId, "D", out _)
                        || !string.Equals(Path.GetFileName(path), request.OperationId + (rejected ? ".rejected" : ".pending"), StringComparison.Ordinal)
                        || string.IsNullOrWhiteSpace(request.ExpectedLogbookId) || request.Qso is null)
                    {
                        throw new InvalidDataException("Invalid pending QSO operation.");
                    }
                    Pending.Add(new PendingQsoOperation(request, rejected));
                }
                catch (Exception ex) when (ex is IOException or InvalidDataException or UnauthorizedAccessException or InvalidProtocolBufferException)
                {
                    LoadError = true;
                }
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or InvalidProtocolBufferException)
        {
            LoadError = true;
        }
    }

    internal ObservableCollection<PendingQsoOperation> Pending { get; } = [];
    internal bool LoadError { get; }
    internal event Action<PendingQsoOperation, LogQsoOnceResponse>? Resolved;

    internal bool IsSavingCallsign(string callsign) =>
        _preparing.Contains(callsign.Trim()) || Pending.Any(operation => operation.IsSaving && operation.Matches(callsign));

    internal bool HasPendingCallsign(string callsign) =>
        Pending.Any(operation => !operation.IsRejected && operation.Matches(callsign));

    internal static string DefaultDirectory => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "QsoRipper", "pending-gui-qsos");

    internal async Task<(PendingQsoOperation Operation, LogQsoOnceResponse Response)> SubmitAsync(
        QsoRecord qso, Action<PendingQsoOperation>? staged = null)
    {
        if (LoadError)
        {
            throw new InvalidDataException("A pending QSO file could not be read.");
        }
        // The logger and the full card share this reservation before a durable request exists.
        var callsign = qso.WorkedCallsign.Trim();
        if (HasPendingCallsign(callsign) || !_preparing.Add(callsign))
        {
            throw new InvalidOperationException("This callsign already has a pending QSO.");
        }
        PendingQsoOperation operation;
        try
        {
            var draft = qso.Clone();
            var identity = await _engine.GetLogbookIdentityAsync();
            if (string.IsNullOrWhiteSpace(identity.LogbookId))
            {
                throw new InvalidDataException("The engine returned an empty logbook identity.");
            }
            operation = new PendingQsoOperation(new LogQsoOnceRequest
            {
                OperationId = Guid.NewGuid().ToString("D"),
                ExpectedLogbookId = identity.LogbookId,
                Qso = draft,
            });
            Save(operation);
        }
        finally
        {
            _preparing.Remove(callsign);
        }
        return (operation, await SendAsync(operation, isNew: true, staged));
    }

    internal Task<LogQsoOnceResponse> RetryAsync(PendingQsoOperation operation) =>
        SendAsync(operation, isNew: false);

    private async Task<LogQsoOnceResponse> SendAsync(
        PendingQsoOperation operation, bool isNew, Action<PendingQsoOperation>? staged = null)
    {
        if (operation.IsRejected)
        {
            throw new InvalidOperationException("This QSO was rejected. Restore or discard its draft.");
        }
        if (operation.IsSaving)
        {
            throw new InvalidOperationException("This QSO save is already in progress.");
        }
        operation.IsSaving = true;
        try
        {
            if (isNew)
            {
                Pending.Add(operation);
                staged?.Invoke(operation);
            }
            var identity = await _engine.GetLogbookIdentityAsync();
            if (!string.Equals(identity.LogbookId, operation.Request.ExpectedLogbookId, StringComparison.Ordinal))
            {
                throw new InvalidOperationException("The current logbook does not match the pending QSO.");
            }
            var response = await _engine.LogQsoOnceAsync(operation.Request);
            if (response.Disposition == LogQsoOnceDisposition.Rejected)
            {
                if (response.LocalId.Length != 0
                    || response.QsoState != LogQsoOnceQsoState.Unspecified
                    || response.QrzSyncState != LogQsoOnceSyncState.Unspecified
                    || response.LotwSyncState != LogQsoOnceSyncState.Unspecified
                    || response.HasQrzLogid || response.HasQrzSyncError || response.HasLotwSyncError)
                {
                    throw new InvalidDataException("The engine returned an invalid rejection.");
                }
                MarkRejected(operation);
                Resolved?.Invoke(operation, response);
                return response;
            }
            if (response.Disposition is not (LogQsoOnceDisposition.Inserted or LogQsoOnceDisposition.Replayed)
                || response.QsoState is not (LogQsoOnceQsoState.Active or LogQsoOnceQsoState.Deleted or LogQsoOnceQsoState.Purged)
                || !ValidSyncState(operation.Request.SyncToQrz, response.QrzSyncState)
                || !ValidSyncState(operation.Request.SyncToLotw, response.LotwSyncState)
                || !Guid.TryParseExact(response.LocalId, "D", out var localId)
                || localId == Guid.Empty
                || !string.Equals(localId.ToString("D"), response.LocalId, StringComparison.Ordinal))
            {
                throw new InvalidDataException("The engine did not return a definitive QSO state.");
            }
            Remove(operation);
            Resolved?.Invoke(operation, response);
            return response;
        }
        finally { operation.IsSaving = false; }
    }

    private static bool ValidSyncState(bool requested, LogQsoOnceSyncState state) => requested
        ? state is LogQsoOnceSyncState.Succeeded or LogQsoOnceSyncState.Failed or LogQsoOnceSyncState.Unknown
        : state == LogQsoOnceSyncState.NotRequested;

    internal static string SyncNotice(LogQsoOnceResponse response)
    {
        var notices = new List<string>();
        if (response.QrzSyncState == LogQsoOnceSyncState.Unknown || response.LotwSyncState == LogQsoOnceSyncState.Unknown)
        {
            notices.Add("Remote sync status UNKNOWN. Review uploads in Tools.");
        }
        if (response.QrzSyncState == LogQsoOnceSyncState.Failed)
        {
            notices.Add("QRZ sync was not sent.");
        }
        if (response.LotwSyncState == LogQsoOnceSyncState.Failed)
        {
            notices.Add("LoTW sync was not sent.");
        }
        const string duplicateNotice = "QRZ reports a possible duplicate. Check the remote log before retrying.";
        if (response.HasQrzSyncError && string.Equals(response.QrzSyncError, duplicateNotice, StringComparison.Ordinal))
        {
            notices.Add(duplicateNotice);
        }
        return notices.Count == 0 ? string.Empty : " " + string.Join(" ", notices);
    }

    internal void DiscardRejected(PendingQsoOperation operation)
    {
        if (!operation.IsRejected || !Pending.Contains(operation))
        {
            throw new InvalidOperationException("The selected QSO is not a rejected draft.");
        }
        Remove(operation);
    }

    internal void RetireRejectedAfterStaging(PendingQsoOperation? operation)
    {
        if (operation is null || !operation.IsRejected || !Pending.Contains(operation))
        {
            return;
        }
        try
        {
            Remove(operation);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            // Keep both entries if the old draft cannot be retired safely.
        }
    }

    private void MarkRejected(PendingQsoOperation operation)
    {
        if (_directory is not null)
        {
            ValidateDirectory(_directory, allowMissing: false);
            var pendingPath = Path.Combine(_directory, operation.Request.OperationId + ".pending");
            ValidateFile(pendingPath);
            File.Move(pendingPath, Path.Combine(_directory, operation.Request.OperationId + ".rejected"));
            operation.IsRejected = true;
            SyncDirectory(_directory);
        }
        else
        {
            operation.IsRejected = true;
        }
    }

    private void Save(PendingQsoOperation operation)
    {
        if (_directory is null)
        {
            return;
        }
        if (OperatingSystem.IsWindows())
        {
            ValidateDirectory(_directory, allowMissing: true);
            Directory.CreateDirectory(_directory);
        }
        else
        {
            CreatePrivateDirectory(_directory);
        }
        ValidateDirectory(_directory, allowMissing: false);
        if (operation.Request.CalculateSize() > MaxPendingBytes)
        {
            throw new InvalidDataException("The pending QSO is too large.");
        }
        var path = Path.Combine(_directory, operation.Request.OperationId + ".pending");
        var temporary = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            var options = new FileStreamOptions { Mode = FileMode.CreateNew, Access = FileAccess.Write, Share = FileShare.None };
            if (!OperatingSystem.IsWindows())
            {
                options.UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite;
            }
            using (var stream = new FileStream(temporary, options))
            {
                operation.Request.WriteTo(stream);
                stream.Flush(flushToDisk: true);
            }
            File.Move(temporary, path);
            SyncDirectory(_directory);
        }
        finally
        {
            File.Delete(temporary);
        }
    }

    [System.Runtime.Versioning.UnsupportedOSPlatform("windows")]
    private static void CreatePrivateDirectory(string directory)
    {
        ValidateDirectory(directory, allowMissing: true);
        var missing = new Stack<string>();
        var current = directory;
        while (!Directory.Exists(current))
        {
            missing.Push(current);
            current = Path.GetDirectoryName(current)
                ?? throw new IOException("Cannot locate the pending QSO directory parent.");
        }
        while (missing.TryPop(out var path))
        {
            Directory.CreateDirectory(path, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
            ValidateDirectory(path, allowMissing: false);
            SyncDirectory(Path.GetDirectoryName(path)!);
        }
    }

    private static bool ValidateDirectory(string directory, bool allowMissing)
    {
        var fullPath = Path.GetFullPath(directory);
        var current = fullPath;
        var found = true;
        while (current is not null)
        {
            try
            {
                var attributes = File.GetAttributes(current);
                if ((attributes & FileAttributes.ReparsePoint) != 0 || (attributes & FileAttributes.Directory) == 0)
                {
                    throw new IOException("The pending QSO directory path is unsafe.");
                }
                if (current == fullPath && !OperatingSystem.IsWindows() && (File.GetUnixFileMode(current) & OtherAccess) != 0)
                {
                    throw new IOException("The pending QSO directory is not private.");
                }
            }
            catch (Exception ex) when (ex is FileNotFoundException or DirectoryNotFoundException)
            {
                found = false;
                if (!allowMissing)
                {
                    throw;
                }
            }
            current = Path.GetDirectoryName(current);
        }
        return found;
    }

    private static void ValidateFile(string path)
    {
        var attributes = File.GetAttributes(path);
        if ((attributes & (FileAttributes.ReparsePoint | FileAttributes.Directory)) != 0
            || (!OperatingSystem.IsWindows() && (File.GetUnixFileMode(path) & OtherAccess) != 0))
        {
            throw new IOException("The pending QSO file is unsafe.");
        }
    }

    private void Remove(PendingQsoOperation operation)
    {
        if (_directory is not null)
        {
            ValidateDirectory(_directory, allowMissing: false);
            var path = Path.Combine(_directory, operation.Request.OperationId + (operation.IsRejected ? ".rejected" : ".pending"));
            try
            {
                ValidateFile(path);
                File.Delete(path);
            }
            catch (FileNotFoundException)
            {
                // A prior delete may have succeeded before the directory sync failed.
            }
            SyncDirectory(_directory);
        }
        Pending.Remove(operation);
    }

    private static void SyncDirectory(string directory)
    {
        if (!OperatingSystem.IsLinux())
        {
            return;
        }
        var descriptor = open(System.Text.Encoding.UTF8.GetBytes(directory + '\0'), 0x10000);
        if (descriptor < 0)
        {
            throw new IOException("Cannot open the pending QSO directory.", new Win32Exception(Marshal.GetLastPInvokeError()));
        }
        try
        {
            if (fsync(descriptor) != 0)
            {
                throw new IOException("Cannot sync the pending QSO directory.", new Win32Exception(Marshal.GetLastPInvokeError()));
            }
        }
        finally
        {
            _ = close(descriptor);
        }
    }

    [DefaultDllImportSearchPaths(DllImportSearchPath.SafeDirectories)]
    [DllImport("libc", SetLastError = true)]
    private static extern int open(byte[] path, int flags);

    [DefaultDllImportSearchPaths(DllImportSearchPath.SafeDirectories)]
    [DllImport("libc", SetLastError = true)]
    private static extern int fsync(int descriptor);

    [DefaultDllImportSearchPaths(DllImportSearchPath.SafeDirectories)]
    [DllImport("libc", SetLastError = true)]
    private static extern int close(int descriptor);
}

internal sealed class PendingQsoOperation(LogQsoOnceRequest request, bool isRejected = false) : ObservableObject
{
    private readonly LogQsoOnceRequest _request = request.Clone();
    private bool _isRejected = isRejected;
    private bool _isSaving;
    internal LogQsoOnceRequest Request => _request.Clone();
    internal bool Matches(string callsign) =>
        string.Equals(_request.Qso.WorkedCallsign.Trim(), callsign.Trim(), StringComparison.OrdinalIgnoreCase);
    internal bool IsSaving
    {
        get => _isSaving;
        set => SetProperty(ref _isSaving, value);
    }

    public bool IsRejected
    {
        get => _isRejected;
        internal set
        {
            if (SetProperty(ref _isRejected, value))
            {
                OnPropertyChanged(nameof(Label));
            }
        }
    }
    public string Label => $"{(IsRejected ? "REJECTED " : string.Empty)}{_request.Qso.WorkedCallsign} ({_request.OperationId[..8]})";
}
