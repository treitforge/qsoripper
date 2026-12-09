using System.Runtime.InteropServices;
using Google.Protobuf;
using QsoRipper.Services;

namespace QsoRipper.Cli.Commands;

internal sealed class PendingCreateJournal(string path)
{
    private const int MaximumRequestBytes = 4 * 1024 * 1024;
    private const UnixFileMode PrivateDirectory = UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute;
    private const UnixFileMode PrivateFile = UnixFileMode.UserRead | UnixFileMode.UserWrite;

    public static PendingCreateJournal ForCurrentUser()
    {
        string? root;
        if (OperatingSystem.IsWindows())
        {
            root = Environment.GetEnvironmentVariable("LOCALAPPDATA");
        }
        else
        {
            root = Environment.GetEnvironmentVariable("XDG_DATA_HOME");
            if (string.IsNullOrEmpty(root) || !Path.IsPathFullyQualified(root))
            {
                var homeDirectory = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
                root = string.IsNullOrEmpty(homeDirectory) ? null : Path.Combine(homeDirectory, ".local", "share");
            }
        }
        if (string.IsNullOrEmpty(root) || !Path.IsPathFullyQualified(root))
        {
            throw new IOException("The pending QSO directory is unavailable.");
        }
        return new PendingCreateJournal(Path.Combine(root, "QsoRipper", "win32-pending-creates"));
    }

    public void Persist(LogQsoOnceRequest request)
    {
        Validate(request);
        if (request.CalculateSize() > MaximumRequestBytes)
        { throw new IOException("The pending QSO is too large."); }
        var data = request.ToByteArray();
        if (data.Length > MaximumRequestBytes)
        { throw new IOException("The pending QSO is too large."); }
        ValidateDirectory(create: true);
        var destination = PathFor(request.OperationId);
        var temporary = Path.Combine(path, ".pending-" + Guid.NewGuid().ToString("D"));
        try
        {
            var options = new FileStreamOptions { Mode = FileMode.CreateNew, Access = FileAccess.Write, Share = FileShare.None };
            if (!OperatingSystem.IsWindows())
            { options.UnixCreateMode = PrivateFile; }
            using (var stream = new FileStream(temporary, options))
            {
                stream.Write(data);
                stream.Flush(flushToDisk: true);
            }
            File.Move(temporary, destination, overwrite: false);
            SyncDirectory(path);
        }
        finally
        {
            if (File.Exists(temporary))
            { File.Delete(temporary); }
        }
    }

    public IReadOnlyList<LogQsoOnceRequest> Load()
    {
        if (!ValidateDirectory(create: false))
        { return []; }
        var entries = new List<LogQsoOnceRequest>();
        foreach (var name in Directory.EnumerateFiles(path, "*.qso").Order(StringComparer.Ordinal))
        {
            var info = new FileInfo(name);
            if ((info.Attributes & FileAttributes.ReparsePoint) != 0 || info.Length > MaximumRequestBytes)
            { throw new IOException("The pending QSO file is invalid."); }
            if (!OperatingSystem.IsWindows() && (File.GetUnixFileMode(name) & NonOwnerAccess) != 0)
            { throw new IOException("The pending QSO file is not private."); }
            LogQsoOnceRequest request;
            try
            {
                using var stream = new FileStream(name, FileMode.Open, FileAccess.Read, FileShare.Read);
                using var buffer = new MemoryStream();
                var chunk = new byte[8192];
                int count;
                while ((count = stream.Read(chunk)) > 0)
                {
                    if (buffer.Length + count > MaximumRequestBytes)
                    { throw new IOException("The pending QSO file is too large."); }
                    buffer.Write(chunk, 0, count);
                }
                request = LogQsoOnceRequest.Parser.ParseFrom(buffer.ToArray());
            }
            catch (InvalidProtocolBufferException) { throw new IOException("The pending QSO file is invalid."); }
            Validate(request);
            if (!string.Equals(Path.GetFileName(name), request.OperationId + ".qso", StringComparison.Ordinal))
            { throw new IOException("The pending QSO identifier does not match its file."); }
            entries.Add(request);
        }
        return entries;
    }

    public void Remove(LogQsoOnceRequest request)
    {
        Validate(request);
        if (!ValidateDirectory(create: false))
        { return; }
        File.Delete(PathFor(request.OperationId));
        SyncDirectory(path);
    }

    private string PathFor(string id) => Path.Combine(path, id + ".qso");

    private const UnixFileMode NonOwnerAccess = UnixFileMode.GroupRead | UnixFileMode.GroupWrite | UnixFileMode.GroupExecute |
        UnixFileMode.OtherRead | UnixFileMode.OtherWrite | UnixFileMode.OtherExecute;
    private const UnixFileMode NonOwnerWrite = UnixFileMode.GroupWrite | UnixFileMode.OtherWrite;

    private bool ValidateDirectory(bool create)
    {
        var fullPath = Path.TrimEndingDirectorySeparator(Path.GetFullPath(path));
        var root = Path.GetPathRoot(fullPath) ?? throw new IOException("The pending QSO directory is unavailable.");
        var components = fullPath[root.Length..].Split(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
        var current = root;
        CheckDirectory(current, final: false);
        for (var index = 0; index < components.Length; index++)
        {
            if (components[index].Length == 0)
            { continue; }
            var parent = current;
            current = Path.Combine(current, components[index]);
            try
            { _ = File.GetAttributes(current); }
            catch (FileNotFoundException)
            {
                if (!create)
                { return false; }
                if (OperatingSystem.IsWindows())
                { Directory.CreateDirectory(current); }
                else
                { Directory.CreateDirectory(current, PrivateDirectory); }
                SyncDirectory(parent);
            }
            catch (DirectoryNotFoundException)
            {
                if (!create)
                { return false; }
                throw new IOException("The pending QSO directory is unavailable.");
            }
            CheckDirectory(current, final: index == components.Length - 1);
        }
        return true;
    }

    private static void CheckDirectory(string directory, bool final)
    {
        var attributes = File.GetAttributes(directory);
        if ((attributes & FileAttributes.ReparsePoint) != 0 || (attributes & FileAttributes.Directory) == 0)
        { throw new IOException("The pending QSO directory is invalid."); }
        if (!OperatingSystem.IsWindows())
        {
            var mode = File.GetUnixFileMode(directory);
            if ((final && (mode & NonOwnerAccess) != 0) ||
                (!final && (mode & NonOwnerWrite) != 0 && (mode & UnixFileMode.StickyBit) == 0))
            { throw new IOException("The pending QSO directory is not private."); }
        }
    }

    private static void SyncDirectory(string directory)
    {
        if (OperatingSystem.IsWindows())
        { return; }
        var descriptor = OpenDirectory(directory, 0);
        if (descriptor < 0)
        { throw new IOException("Cannot sync the pending QSO directory."); }
        try
        {
            if (SyncDescriptor(descriptor) != 0)
            { throw new IOException("Cannot sync the pending QSO directory."); }
        }
        finally { _ = CloseDescriptor(descriptor); }
    }

#pragma warning disable SYSLIB1054 // These small POSIX calls work without enabling unsafe code in the CLI.
    [DllImport("libc", EntryPoint = "open", SetLastError = true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.SafeDirectories)]
    private static extern int OpenDirectory([MarshalAs(UnmanagedType.LPUTF8Str)] string path, int flags);
    [DllImport("libc", EntryPoint = "fsync", SetLastError = true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.SafeDirectories)]
    private static extern int SyncDescriptor(int descriptor);
    [DllImport("libc", EntryPoint = "close", SetLastError = true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.SafeDirectories)]
    private static extern int CloseDescriptor(int descriptor);
#pragma warning restore SYSLIB1054

    private static void Validate(LogQsoOnceRequest request)
    {
        if (!Guid.TryParseExact(request.OperationId, "D", out var operation) || operation == Guid.Empty ||
            !string.Equals(operation.ToString("D"), request.OperationId, StringComparison.Ordinal) ||
            !Guid.TryParseExact(request.ExpectedLogbookId, "D", out var logbook) || logbook == Guid.Empty ||
            !string.Equals(logbook.ToString("D"), request.ExpectedLogbookId, StringComparison.Ordinal) || request.Qso is null)
        {
            throw new IOException("The pending QSO is invalid.");
        }
    }
}
