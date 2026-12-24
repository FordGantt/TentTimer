using System.Runtime.InteropServices;
using TentTimer.Core;

namespace TentTimer.Platform.Mac;

// HOME and the launch environment are not an authority for a scheduled process.
internal static class MacProfile
{
    const string SystemLibrary = "/usr/lib/libSystem.B.dylib";

    internal static string Canonical(string directory)
    {
        var buffer = Marshal.AllocHGlobal(16384);
        string? home;
        try
        {
            if (!AppPaths.UsesDefaultDirectory ||
                getpwuid_r(getuid(), out var account, buffer, 16384, out var result) != 0 || result == 0)
                throw Denied();
            home = Marshal.PtrToStringUTF8(account.Home);
        }
        finally { Marshal.FreeHGlobal(buffer); }
        if (string.IsNullOrEmpty(home) || !Path.IsPathFullyQualified(home)) throw Denied();
        var expected = Path.Combine(home, "Library", "Application Support", AppPaths.ProductName);
        if (Path.GetFullPath(directory) != expected) throw Denied();
        var resolved = realpath(directory, 0);
        if (resolved == 0) throw Denied();
        try { return Marshal.PtrToStringUTF8(resolved) == expected ? expected : throw Denied(); }
        finally { free(resolved); }
    }

    static UnauthorizedAccessException Denied() => new(UiText.Get("ScheduleReview"));

    [StructLayout(LayoutKind.Sequential)]
    struct Passwd
    {
        public nint Name, Password;
        public uint Uid, Gid;
        public long Change;
        public nint Class, Gecos, Home, Shell;
        public long Expire;
        public int Fields;
    }

    [DllImport(SystemLibrary, EntryPoint = "getppid")]
    internal static extern int ParentPid();
    [DllImport(SystemLibrary)]
    static extern uint getuid();
    [DllImport(SystemLibrary)]
    static extern int getpwuid_r(uint uid, out Passwd record, nint buffer, nuint size, out nint result);
    [DllImport(SystemLibrary)]
    static extern nint realpath([MarshalAs(UnmanagedType.LPUTF8Str)] string path, nint buffer);
    [DllImport(SystemLibrary)]
    static extern void free(nint address);
}
