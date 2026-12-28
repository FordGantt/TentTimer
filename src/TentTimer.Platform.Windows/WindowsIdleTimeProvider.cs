using TentTimer.Core;
using static TentTimer.Platform.Windows.NativeMethods;

namespace TentTimer.Platform.Windows;

public sealed class WindowsIdleTimeProvider : ISessionActivity
{
    public DesktopState Session => WindowsSession.Current;

    // Sleep retains its previous conservative fallback. Power reminders can distinguish a read error.
    public TimeSpan IdleTime => ReadIdleTime() ?? TimeSpan.Zero;

    public TimeSpan? ReadIdleTime()
    {
        var info = new LASTINPUTINFO { cbSize = (uint)System.Runtime.InteropServices.Marshal.SizeOf<LASTINPUTINFO>() };
        if (!GetLastInputInfo(ref info)) return null;
        // LASTINPUTINFO uses the Win32 tick clock, including time asleep. Both values wrap every ~49.7 days.
        return TimeSpan.FromMilliseconds(unchecked((uint)GetTickCount64() - info.dwTime));
    }
}
