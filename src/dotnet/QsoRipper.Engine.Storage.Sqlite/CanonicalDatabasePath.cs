using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace QsoRipper.Engine.Storage.Sqlite;

internal static class CanonicalDatabasePath
{
    public static string Get(string path)
    {
        if (OperatingSystem.IsWindows())
        {
            using var handle = File.OpenHandle(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            var buffer = new char[512];
            var length = GetFinalPathNameByHandle(handle, buffer, buffer.Length, 0);
            if (length == 0)
            {
                throw new Win32Exception(Marshal.GetLastPInvokeError());
            }
            if (length >= buffer.Length)
            {
                buffer = new char[checked((int)length + 1)];
                length = GetFinalPathNameByHandle(handle, buffer, buffer.Length, 0);
                if (length == 0 || length >= buffer.Length)
                {
                    throw new IOException("Could not resolve the database path.");
                }
            }
            return new string(buffer, 0, checked((int)length));
        }
        var pointer = RealPath(path, IntPtr.Zero);
        if (pointer == IntPtr.Zero)
        {
            throw new Win32Exception(Marshal.GetLastPInvokeError());
        }
        try
        {
            return Marshal.PtrToStringUTF8(pointer) ?? throw new IOException("Could not resolve the database path.");
        }
        finally
        {
            Free(pointer);
        }
    }

#pragma warning disable SYSLIB1054 // Platform-specific signatures require runtime marshalling.
    [DllImport("kernel32.dll", EntryPoint = "GetFinalPathNameByHandleW", CharSet = CharSet.Unicode, SetLastError = true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static extern uint GetFinalPathNameByHandle(SafeFileHandle handle, [Out] char[] path, int length, uint flags);

#pragma warning disable CA2101 // POSIX realpath takes a UTF-8 path, not UTF-16.
    [DllImport("libc", EntryPoint = "realpath", CharSet = CharSet.Ansi, SetLastError = true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static extern IntPtr RealPath([MarshalAs(UnmanagedType.LPUTF8Str)] string path, IntPtr resolvedPath);
#pragma warning restore CA2101

    [DllImport("libc", EntryPoint = "free")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static extern void Free(IntPtr pointer);
#pragma warning restore SYSLIB1054
}
