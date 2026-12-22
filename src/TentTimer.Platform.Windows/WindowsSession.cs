using System.Runtime.InteropServices;
using System.Text;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>Query only this process's Windows session. Never switches desktops, unlocks or requests credentials.</summary>
public static class WindowsSession
{
    public static DesktopState Current
    {
        get
        {
            if (!Environment.UserInteractive || !Query(out var info)) return DesktopState.Unavailable;
            if (info.ConnectionState != 0) return DesktopState.LoggedOut; // WTSActive
            if (info.Flags == 0) return DesktopState.Locked;
            if (info.Flags != 1) return DesktopState.Unavailable;
            // A WTS-unlocked session can still be displaying UAC's secure desktop.
            var desktop = OpenInputDesktop(0, false, 0x0001); // DESKTOP_READOBJECTS
            if (desktop == 0) return DesktopState.Unavailable;
            try
            {
                var name = new StringBuilder(128);
                return GetUserObjectInformationW(desktop, 2, name, name.Capacity * sizeof(char), out _) &&
                       string.Equals(name.ToString(), "Default", StringComparison.OrdinalIgnoreCase)
                    ? DesktopState.Ready : DesktopState.Unavailable;
            }
            finally { CloseDesktop(desktop); }
        }
    }

    public static DateTimeOffset? LastSignIn
    {
        get
        {
            if (!Query(out var info) || info.LogonTime <= 0) return null;
            try
            {
                var instant = DateTimeOffset.FromFileTime(info.LogonTime);
                return instant.Year >= 1970 && instant <= DateTimeOffset.Now ? instant : null;
            }
            catch (ArgumentOutOfRangeException) { return null; }
        }
    }

    static bool Query(out SessionData info)
    {
        info = default;
        const int currentSession = -1, sessionInfoEx = 25;
        if (!WTSQuerySessionInformationW(0, currentSession, sessionInfoEx, out var buffer, out var size)) return false;
        try
        {
            if (buffer == 0 || size < Marshal.SizeOf<SessionInfo>()) return false;
            var value = Marshal.PtrToStructure<SessionInfo>(buffer);
            if (value.Level != 1) return false;
            info = value.Data;
            return true;
        }
        finally { WTSFreeMemory(buffer); }
    }

    // Prefixes from WTSINFOEXW and WTSINFOEX_LEVEL1_W. Skip the fixed WCHAR arrays without reading names.
    [StructLayout(LayoutKind.Sequential)]
    struct SessionInfo { public int Level; public SessionData Data; }

    [StructLayout(LayoutKind.Sequential, Size = (33 + 21 + 18) * sizeof(char))]
    struct NameSlots { }

    [StructLayout(LayoutKind.Sequential)]
    struct SessionData
    {
        public int Id, ConnectionState, Flags;
        public NameSlots Reserved;
        public long LogonTime;
    }

    [DllImport("wtsapi32.dll", ExactSpelling = true)]
    static extern bool WTSQuerySessionInformationW(nint server, int session, int type, out nint info, out int size);
    [DllImport("wtsapi32.dll")]
    static extern void WTSFreeMemory(nint buffer);
    [DllImport("user32.dll")]
    static extern nint OpenInputDesktop(uint flags, bool inherit, uint access);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    static extern bool GetUserObjectInformationW(nint handle, int kind, StringBuilder data, int size, out int needed);
    [DllImport("user32.dll")]
    static extern bool CloseDesktop(nint desktop);
}
