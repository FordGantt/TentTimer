using System.Diagnostics;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace TentTimer.Platform.Windows;

/// <summary>One local, non-hybrid shutdown. Windows refuses if another user is signed in.</summary>
internal static class LockedShutdown
{
    internal const int MachineLocked = 1271;
    const uint ForceSelf = 0x02, Restart = 0x04, PowerOff = 0x08;
    internal static uint Flags(bool restart) => (restart ? Restart : PowerOff) | ForceSelf; // Never SHUTDOWN_FORCE_OTHERS.
    const uint PlannedApplication = 0x80040000;

    internal static int Request(bool restart)
    {
        const uint tokenQuery = 0x08, tokenAdjustPrivileges = 0x20, enabled = 0x02;
        using var process = Process.GetCurrentProcess();
        if (!OpenProcessToken(process.SafeHandle, tokenQuery | tokenAdjustPrivileges, out var token))
            return LastError();
        using (token)
        {
            if (!LookupPrivilegeValueW(null, "SeShutdownPrivilege", out var id)) return LastError();
            var required = new Privileges { Count = 1, Id = id, Attributes = enabled };
            // Enable only an already assigned right in this --run process. Never request elevation.
            if (!AdjustTokenPrivileges(token, false, ref required, Marshal.SizeOf<Privileges>(), out var prior, out _))
                return LastError();
            var error = Marshal.GetLastPInvokeError(); // TRUE can still mean ERROR_NOT_ALL_ASSIGNED.
            if (error != 0) return error;
            try
            {
                if (WindowsSession.Current != TentTimer.Core.DesktopState.Locked) return MachineLocked;
                return InitiateShutdownW(null, null, 0, Flags(restart), PlannedApplication);
            }
            finally
            {
                if (prior.Count != 0)
                    AdjustTokenPrivileges(token, false, ref prior, Marshal.SizeOf<Privileges>(), out _, out _);
            }
        }
    }

    static int LastError()
    {
        var error = Marshal.GetLastPInvokeError();
        return error != 0 ? error : 5; // Never report success for a failed Win32 call.
    }

    [StructLayout(LayoutKind.Sequential)]
    struct Luid { public uint Low; public int High; }

    [StructLayout(LayoutKind.Sequential)]
    struct Privileges { public uint Count; public Luid Id; public uint Attributes; }

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool OpenProcessToken(SafeProcessHandle process, uint access, out SafeAccessTokenHandle token);

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    static extern bool LookupPrivilegeValueW(string? system, string name, out Luid id);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool AdjustTokenPrivileges(SafeAccessTokenHandle token, bool disableAll,
        ref Privileges requested, int size, out Privileges previous, out int length);

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    static extern int InitiateShutdownW(string? machine, string? message, uint seconds, uint flags, uint reason);
}
