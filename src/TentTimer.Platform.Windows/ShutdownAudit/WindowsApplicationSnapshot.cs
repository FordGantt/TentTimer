using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>
/// Use only visible top-level application windows on this desktop. Do not read window text,
/// enumerate documents, inspect memory or send an activation or input event.
/// </summary>
public sealed class WindowsApplicationSnapshot : IApplicationSnapshot
{
    const uint ToolWindow = 0x80, AppWindow = 0x40000;
    const int GwlExStyle = -20, GwOwner = 4, Cloaked = 14;
    static readonly TimeSpan TimeBudget = TimeSpan.FromSeconds(2);
    static readonly HashSet<string> Background = new(StringComparer.OrdinalIgnoreCase)
    {
        AppPaths.ProductName + ".exe", AppPaths.LegacyProductName + ".exe", "PowerPlan.exe", "ApplicationFrameHost.exe", "ShellExperienceHost.exe",
        "ShellHost.exe", "StartMenuExperienceHost.exe", "TextInputHost.exe", "SearchHost.exe",
        "LockApp.exe", "LogonUI.exe", "RuntimeBroker.exe", "SystemSettingsBroker.exe",
        "Widgets.exe", "sihost.exe", "svchost.exe", "dwm.exe", "csrss.exe", "winlogon.exe",
    };

    public ApplicationSnapshot Capture(IReadOnlySet<string> ignored)
    {
        var watch = Stopwatch.StartNew();
        List<nint> windows = [];
        bool incomplete = !EnumWindows((hwnd, _) =>
        {
            if (IsWindowVisible(hwnd) && EligibleStyle(GetWindowLongW(hwnd, GwlExStyle), GetWindow(hwnd, GwOwner) != 0))
                windows.Add(hwnd);
            return windows.Count < 2048 && watch.Elapsed < TimeBudget;
        }, 0);
        using var self = Process.GetCurrentProcess();
        var session = self.SessionId;
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        List<RunningApplication> apps = [];

        foreach (var window in windows.OrderBy(WindowProbe.IsIconic))
        {
            if (watch.Elapsed >= TimeBudget || apps.Count == ApplicationSnapshot.MaxApplications)
            {
                incomplete = true;
                break;
            }
            try
            {
                if (DwmGetWindowAttribute(window, Cloaked, out int hidden, sizeof(int)) == 0 && hidden != 0) continue;
                var kind = ClassName(window);
                if (kind is "" or "Progman" or "WorkerW" or "Shell_TrayWnd" or "Shell_SecondaryTrayWnd") continue;
                int pid = AppProcess(window, kind);
                if (pid <= 0 || pid == Environment.ProcessId) continue;
                using var process = Process.GetProcessById(pid);
                if (process.SessionId != session) continue;

                string name = ShutdownAuditOptions.ProcessName(process.ProcessName);
                if (!Include(name, ignored) || !seen.Add(name)) continue;
                var status = WindowProbe.Status(window);
                var (display, icon) = Metadata(pid, name);
                apps.Add(new(display, name, status, icon));
            }
            catch (Exception ex) when (ex is InvalidOperationException or ArgumentException or Win32Exception
                or NotSupportedException or UnauthorizedAccessException)
            {
                // A window can disappear or belong to a protected process during enumeration.
                incomplete = true;
            }
        }
        return new([.. apps], incomplete);
    }

    internal static bool EligibleStyle(uint style, bool owned) =>
        (style & ToolWindow) == 0 && (!owned || (style & AppWindow) != 0);

    internal static bool Include(string name, IReadOnlySet<string> ignored) =>
        name.Length != 0 && !Background.Contains(name) && !ignored.Contains(name);

    static string ClassName(nint window)
    {
        var value = new StringBuilder(256);
        return GetClassNameW(window, value, value.Capacity) > 0 ? value.ToString() : "";
    }

    static int AppProcess(nint window, string kind)
    {
        GetWindowThreadProcessId(window, out int pid);
        if (kind != "ApplicationFrameWindow") return pid;
        // Packaged apps may be hosted by ApplicationFrameHost. Keep the app's own process.
        EnumChildWindows(window, (child, _) =>
        {
            if (ClassName(child) != "Windows.UI.Core.CoreWindow") return true;
            GetWindowThreadProcessId(child, out int app);
            if (app <= 0 || app == pid) return true;
            pid = app;
            return false;
        }, 0);
        return pid;
    }

    static (string Display, byte[]? Icon) Metadata(int pid, string process)
    {
        string display = Path.GetFileNameWithoutExtension(process);
        using var handle = OpenProcess(0x1000 /* PROCESS_QUERY_LIMITED_INFORMATION */, false, pid);
        int capacity = 2048;
        var path = new StringBuilder(capacity);
        if (handle.IsInvalid || !QueryFullProcessImageNameW(handle, 0, path, ref capacity)) return (display, null);
        string file = path.ToString();
        // Avoid network volumes and shell handlers. Icons come from the local executable's resources.
        if (file.Length < 4 || file[1] != ':' || file[2] != '\\' ||
            !Path.GetFileName(file).Equals(process, StringComparison.OrdinalIgnoreCase) ||
            GetDriveTypeW(file[..3]) != 3 /* DRIVE_FIXED */) return (display, null);
        try
        {
            if (FileVersionInfo.GetVersionInfo(file).FileDescription is { } description && !string.IsNullOrWhiteSpace(description))
                display = description.Trim();
            return (display, ReadIcon(file));
        }
        catch (Exception ex) when (ex is ArgumentException or IOException or ExternalException or
            UnauthorizedAccessException or InvalidOperationException or NotSupportedException or OutOfMemoryException)
        {
            // A damaged or missing executable icon still leaves a useful process and status.
            return (display, null);
        }
    }

    internal static byte[]? ReadIcon(string file)
    {
        using var icon = Icon.ExtractIcon(file, 0, 32);
        if (icon is null) return null;
        using var bitmap = icon.ToBitmap();
        using var png = new MemoryStream();
        bitmap.Save(png, ImageFormat.Png);
        return png.Length <= ApplicationSnapshot.MaxIconBytes ? png.ToArray() : null;
    }

    delegate bool EnumWindow(nint window, nint data);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumWindow callback, nint parameter);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(nint parent, EnumWindow callback, nint parameter);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(nint window);
    [DllImport("user32.dll")] static extern uint GetWindowLongW(nint window, int index);
    [DllImport("user32.dll")] static extern nint GetWindow(nint window, int command);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(nint window, out int process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    static extern int GetClassNameW(nint window, StringBuilder value, int size);
    [DllImport("dwmapi.dll")]
    static extern int DwmGetWindowAttribute(nint window, int attribute, out int value, int size);
    [DllImport("kernel32.dll")] static extern SafeProcessHandle OpenProcess(uint access, bool inherit, int process);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    static extern bool QueryFullProcessImageNameW(SafeProcessHandle process, uint flags, StringBuilder path, ref int capacity);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    static extern uint GetDriveTypeW(string root);
}
