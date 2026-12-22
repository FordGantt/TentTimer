using System.Drawing;
using System.Runtime.InteropServices;

namespace TentTimer.Platform.Windows;

/// <summary>
/// UI Automation and hit tests use physical desktop pixels. WM_MOUSE messages use the
/// receiving HWND's coordinate space. Query rectangles and map points in that window's
/// DPI context, restoring the calling thread immediately, including on error.
/// </summary>
internal static class PointerCoordinates
{
    [StructLayout(LayoutKind.Sequential)]
    struct NativeRect { public int Left, Top, Right, Bottom; }

    // DPI_AWARENESS_PER_MONITOR_AWARE. A per-monitor aware window already uses physical pixels.
    static bool Physical(nint context) => GetAwarenessFromDpiAwarenessContext(context) == 2;

    public static bool TryClientBounds(nint handle, out Rectangle bounds)
    {
        bounds = default;
        var context = GetWindowDpiAwarenessContext(handle);
        if (context == 0) return false;
        var previous = SetThreadDpiAwarenessContext(context);
        if (previous == 0) return false;
        try
        {
            if (!GetClientRect(handle, out var r) ||
                MapRect(handle, 0, ref r, 2) == 0 && Marshal.GetLastPInvokeError() != 0) return false;
            // MapWindowPoints maps both corners as a rectangle, including WS_EX_LAYOUTRTL.
            var topLeft = new Point(r.Left, r.Top);
            var bottomRight = new Point(r.Right - 1, r.Bottom - 1);
            if (!Physical(context) && (!LogicalToPhysicalPointForPerMonitorDPI(handle, ref topLeft) ||
                !LogicalToPhysicalPointForPerMonitorDPI(handle, ref bottomRight))) return false;
            bounds = Rectangle.FromLTRB(topLeft.X, topLeft.Y, bottomRight.X + 1, bottomRight.Y + 1);
            return bounds.Width >= 2 && bounds.Height >= 2;
        }
        finally { SetThreadDpiAwarenessContext(previous); }
    }

    public static bool TryMessagePoint(nint toolbar, out Point point)
    {
        var pos = GetMessagePos();
        point = new((short)pos, (short)(pos >> 16));
        return Physical(GetWindowDpiAwarenessContext(toolbar)) ||
            LogicalToPhysicalPointForPerMonitorDPI(toolbar, ref point);
    }

    public static bool ToReceiver(nint receiver, Point physical, bool wheel, out Point result)
    {
        result = physical;
        var context = GetWindowDpiAwarenessContext(receiver);
        if (context == 0) return false;
        var previous = SetThreadDpiAwarenessContext(context);
        if (previous == 0) return false;
        try
        {
            if (!Physical(context) && !PhysicalToLogicalPointForPerMonitorDPI(receiver, ref result)) return false;
            // WM_MOUSEWHEEL takes screen coordinates. Button and move messages use client coordinates.
            return wheel || MapPoint(0, receiver, ref result, 1) != 0 || Marshal.GetLastPInvokeError() == 0;
        }
        finally { SetThreadDpiAwarenessContext(previous); }
    }

    [DllImport("user32.dll")] static extern nint GetWindowDpiAwarenessContext(nint hwnd);
    [DllImport("user32.dll")] static extern int GetAwarenessFromDpiAwarenessContext(nint context);
    [DllImport("user32.dll")] static extern nint SetThreadDpiAwarenessContext(nint context);
    [DllImport("user32.dll")] static extern bool LogicalToPhysicalPointForPerMonitorDPI(nint hwnd, ref Point point);
    [DllImport("user32.dll")] static extern bool PhysicalToLogicalPointForPerMonitorDPI(nint hwnd, ref Point point);
    [DllImport("user32.dll")] static extern uint GetMessagePos();
    [DllImport("user32.dll")] static extern bool GetClientRect(nint hwnd, out NativeRect rect);
    [DllImport("user32.dll", EntryPoint = "MapWindowPoints", ExactSpelling = true, SetLastError = true)]
    static extern int MapRect(nint from, nint to, ref NativeRect rect, uint count);
    [DllImport("user32.dll", EntryPoint = "MapWindowPoints", ExactSpelling = true, SetLastError = true)]
    static extern int MapPoint(nint from, nint to, ref Point value, uint count);
}
