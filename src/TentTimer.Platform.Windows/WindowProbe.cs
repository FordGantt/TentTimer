using System.Runtime.InteropServices;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>Check the actual window's message loop with a bounded, non-activating WM_NULL.</summary>
internal static class WindowProbe
{
    const uint Block = 1, AbortIfHung = 2, ErrorOnExit = 32;
    const int ErrorTimeout = 1460;

    internal static ApplicationStatus Status(nint window)
    {
        if (SendMessageTimeoutW(window, 0, 0, 0, Block | AbortIfHung | ErrorOnExit, 200, out _) == 0)
            return Marshal.GetLastWin32Error() == ErrorTimeout ? ApplicationStatus.Unresponsive : ApplicationStatus.Unknown;
        return IsIconic(window) ? ApplicationStatus.Minimized : ApplicationStatus.Running;
    }

    [DllImport("user32.dll")] internal static extern bool IsIconic(nint window);
    [DllImport("user32.dll", ExactSpelling = true, SetLastError = true)]
    static extern nint SendMessageTimeoutW(nint window, uint message, nint w, nint l, uint flags, uint timeout, out nuint result);
}
