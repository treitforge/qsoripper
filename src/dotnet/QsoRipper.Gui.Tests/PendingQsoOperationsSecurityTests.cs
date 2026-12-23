using System.Reflection;
using Google.Protobuf;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

public sealed class PendingQsoOperationsSecurityTests
{
    [Fact]
    public void LinkedDirectoryIsRejectedWithoutChangingTargetPermissions()
    {
        if (OperatingSystem.IsWindows())
        { return; }
        using var fixture = new PrivateFixture();
        var target = Path.Combine(fixture.Root, "target");
        Directory.CreateDirectory(target);
        File.SetUnixFileMode(target, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute | UnixFileMode.GroupRead);
        var link = Path.Combine(fixture.Root, "link");
        Directory.CreateSymbolicLink(link, target);
        var store = new PendingQsoOperations(null!, link);
        Assert.True(store.LoadError);
        var operation = CreateOperation();
        Assert.Throws<TargetInvocationException>(() => typeof(PendingQsoOperations).GetMethod("Save", BindingFlags.Instance | BindingFlags.NonPublic)!.Invoke(store, [operation]));
        Assert.True(File.GetUnixFileMode(target).HasFlag(UnixFileMode.GroupRead));
        Assert.Empty(Directory.GetFiles(target));
    }

    [Fact]
    public void LinkedFileIsRejected()
    {
        if (OperatingSystem.IsWindows())
        { return; }
        using var fixture = new PrivateFixture();
        var operation = CreateOperation();
        var target = Path.Combine(fixture.Root, "target");
        File.WriteAllBytes(target, operation.Request.ToByteArray());
        File.CreateSymbolicLink(Path.Combine(fixture.Journal, operation.Request.OperationId + ".pending"), target);
        var store = new PendingQsoOperations(null!, fixture.Journal);
        Assert.True(store.LoadError);
        Assert.Empty(store.Pending);
    }

    [Fact]
    public void InsecureFileIsRejected()
    {
        if (OperatingSystem.IsWindows())
        { return; }
        using var fixture = new PrivateFixture();
        var operation = CreateOperation();
        var path = Path.Combine(fixture.Journal, operation.Request.OperationId + ".pending");
        File.WriteAllBytes(path, operation.Request.ToByteArray());
        File.SetUnixFileMode(path, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.GroupRead);
        var store = new PendingQsoOperations(null!, fixture.Journal);
        Assert.True(store.LoadError);
        Assert.Empty(store.Pending);
    }

    [Fact]
    public void OversizedFileIsRejected()
    {
        using var fixture = new PrivateFixture();
        var operation = CreateOperation();
        var request = operation.Request;
        request.Qso.Comment = new string('x', 1024 * 1024);
        var path = Path.Combine(fixture.Journal, request.OperationId + ".pending");
        File.WriteAllBytes(path, request.ToByteArray());
        if (!OperatingSystem.IsWindows())
        {
            File.SetUnixFileMode(path, UnixFileMode.UserRead | UnixFileMode.UserWrite);
        }
        var store = new PendingQsoOperations(null!, fixture.Journal);
        Assert.True(store.LoadError);
        Assert.Empty(store.Pending);
    }

    [Fact]
    public void InsecureExistingDirectoryIsRejectedWithoutChangingPermissions()
    {
        if (OperatingSystem.IsWindows())
        { return; }
        using var fixture = new PrivateFixture();
        File.SetUnixFileMode(fixture.Journal, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute | UnixFileMode.GroupRead);
        var store = new PendingQsoOperations(null!, fixture.Journal);
        Assert.True(store.LoadError);
        Assert.True(File.GetUnixFileMode(fixture.Journal).HasFlag(UnixFileMode.GroupRead));
    }

    [Fact]
    public void MalformedFileIsReported()
    {
        using var fixture = new PrivateFixture();
        var path = Path.Combine(fixture.Journal, Guid.NewGuid().ToString("D") + ".pending");
        File.WriteAllBytes(path, [0xff]);
        if (!OperatingSystem.IsWindows())
        {
            File.SetUnixFileMode(path, UnixFileMode.UserRead | UnixFileMode.UserWrite);
        }
        var store = new PendingQsoOperations(null!, fixture.Journal);
        Assert.True(store.LoadError);
        Assert.Empty(store.Pending);
    }

    private static PendingQsoOperation CreateOperation() => new(new LogQsoOnceRequest
    {
        OperationId = Guid.NewGuid().ToString("D"),
        ExpectedLogbookId = "test",
        Qso = new QsoRecord { WorkedCallsign = "K1TEST" },
    });

    private sealed class PrivateFixture : IDisposable
    {
        public string Root { get; } = Path.Combine(Path.GetTempPath(), "qso-security-" + Guid.NewGuid().ToString("N"));
        public string Journal => Path.Combine(Root, "journal");
        public PrivateFixture()
        {
            if (OperatingSystem.IsWindows())
            { Directory.CreateDirectory(Journal); }
            else
            { Directory.CreateDirectory(Journal, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute); }
        }
        public void Dispose() => Directory.Delete(Root, recursive: true);
    }
}
