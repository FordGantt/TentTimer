using System.ComponentModel;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Text;
using Microsoft.Win32.SafeHandles;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>Only a visible application in this Windows logon is eligible for explicit selection.</summary>
public sealed class RecorderApplication
{
    public string Path { get; }
    public int ProcessId { get; }
    internal long Creation { get; }
    internal RecorderApplication(string path, int processId, long creation) =>
        (Path, ProcessId, Creation) = (path, processId, creation);

    internal bool Same(RecorderApplication? current) => current is not null
        && current.ProcessId == ProcessId && current.Creation == Creation
        && string.Equals(Path, current.Path, StringComparison.OrdinalIgnoreCase);
}

internal readonly record struct TargetWindow(RecorderApplication App, nint Foreground, nint Root,
    string Class, Rectangle Bounds)
{
    public Point ToPoint(double x, double y) => new(
        Bounds.Left + (int)Math.Round((Bounds.Width - 1) * x),
        Bounds.Top + (int)Math.Round((Bounds.Height - 1) * y));

    public double X(Point point) => (point.X - Bounds.Left) / (double)(Bounds.Width - 1);
    public double Y(Point point) => (point.Y - Bounds.Top) / (double)(Bounds.Height - 1);

    public bool OwnsPoint(Point point, out nint child)
    {
        child = PointerScope.WindowFromPhysicalPoint(point);
        return Bounds.Contains(point) && child != 0 && PointerScope.RootOf(child) == Root
            && PointerScope.Pid(child) == App.ProcessId;
    }

    public bool IsCurrent() =>
        WindowsSession.Current == DesktopState.Ready && PointerScope.Foreground == Foreground &&
        App.Same(PointerScope.Identity(PointerScope.Pid(Foreground))) &&
        PointerScope.TryWindow(App, Foreground, Root) == this;
}

internal static class PointerScope
{
    static readonly HashSet<string> Excluded = new(StringComparer.OrdinalIgnoreCase)
    {
        AppPaths.ProductName, AppPaths.LegacyProductName, "LogonUI", "CredentialUIBroker", "consent", "lsass", "winlogon", "LockApp",
        "SecurityHealthSystray", "SecHealthUI", "SystemSettings", "UserAccountBroker",
        "ApplicationFrameHost", "ShellExperienceHost", "TextInputHost", "Microsoft.AAD.BrokerPlugin",
        "KeePass", "KeePassXC", "Bitwarden", "1Password", "LastPass", "Dashlane", "NordPass",
        "PasswordSafe", "Enpass", "mstsc", "msrdc", "cmd", "pwsh", "powershell", "regedit",
        "wscript", "cscript", "mshta", "rundll32", "msiexec", "mmc", "taskmgr", "conhost",
        "WindowsTerminal", "shutdown", "reg", "schtasks", "runas", "taskkill", "net", "control"
    };

    public static bool AllowedPath(string path)
    {
        if (new AutomationStep { Kind = StepKind.Focus, Target = path }.Validate() is not null ||
            Excluded.Contains(Path.GetFileNameWithoutExtension(path))) return false;
        try
        {
            return string.Equals(Path.GetFullPath(path), path, StringComparison.OrdinalIgnoreCase);
        }
        catch (Exception e) when (e is ArgumentException or IOException or NotSupportedException) { return false; }
    }

    public static int Pid(nint hwnd)
    {
        if (hwnd == 0) return 0;
        GetWindowThreadProcessId(hwnd, out var pid);
        return pid;
    }

    public static nint Foreground => GetForegroundWindow();
    public static nint RootOf(nint child) => GetAncestor(child, 2); // GA_ROOT

    public static RecorderApplication? Identity(int pid)
    {
        if (pid <= 0 || pid == Environment.ProcessId ||
            !ProcessIdToSessionId(pid, out var session) ||
            !ProcessIdToSessionId(Environment.ProcessId, out var ours) || session != ours) return null;
        try
        {
            using var process = OpenProcess(0x1000, false, pid); // PROCESS_QUERY_LIMITED_INFORMATION
            if (process.IsInvalid || !GetProcessTimes(process, out var created, out _, out _, out _) ||
                !OpenProcessToken(process, 0x0008, out var token)) return null; // TOKEN_QUERY
            using (token)
            using (var me = WindowsIdentity.GetCurrent())
            using (var owner = new WindowsIdentity(token.DangerousGetHandle()))
            {
                // Do not record or operate elevated applications, even if TentTimer itself is elevated.
                if (me.User is not { } user || owner.User is not { } subject || !user.Equals(subject) ||
                    !GetTokenInformation(token, 20, out var elevation, sizeof(int), out _) || elevation != 0)
                    return null;
            }
            int length = 2048;
            var path = new StringBuilder(length);
            if (!QueryFullProcessImageNameW(process, 0, path, ref length)) return null;
            var value = path.ToString();
            return AllowedPath(value) ? new RecorderApplication(value, pid, created) : null;
        }
        catch (Exception e) when (e is Win32Exception or ArgumentException or UnauthorizedAccessException
            or System.Security.SecurityException or InvalidOperationException) { return null; }
    }

    public static IReadOnlyList<RecorderApplication> Applications()
    {
        if (WindowsSession.Current != DesktopState.Ready) return [];
        var ids = new HashSet<int>();
        EnumWindows((handle, _) =>
        {
            if (IsWindowVisible(handle) && GetWindow(handle, 4) == 0 &&
                GetClientRect(handle, out var bounds) && bounds.Right > 20 && bounds.Bottom > 20 &&
                DwmGetWindowAttribute(handle, 14, out var cloaked, sizeof(int)) == 0 && cloaked == 0)
                ids.Add(Pid(handle));
            return true;
        }, 0);
        return ids.Select(Identity).OfType<RecorderApplication>()
            .OrderBy(a => Path.GetFileName(a.Path), StringComparer.CurrentCultureIgnoreCase).ToList();
    }

    public static bool Visible(nint bar)
    {
        if (bar == 0 || !IsWindowVisible(bar) || IsIconic(bar) ||
            !GetWindowRect(bar, out var r) || r.Right <= r.Left || r.Bottom <= r.Top) return false;
        // A minimized, covered, or off-screen toolbar is not an acceptable recording indicator.
        bool Shows(double x, double y) => RootOf(WindowFromPoint(new Point(
            r.Left + (int)(x * (r.Right - r.Left)), r.Top + (int)(y * (r.Bottom - r.Top))))) == bar;
        return Shows(.5, .2) && Shows(.16, .7) && Shows(.84, .7);
    }

    public static TargetWindow? TryWindow(RecorderApplication app, nint foreground, nint root)
    {
        if (root == 0 || !IsWindowVisible(root) || IsIconic(root) || Pid(root) != app.ProcessId ||
            foreground != Foreground || Pid(foreground) != app.ProcessId ||
            !PointerCoordinates.TryClientBounds(root, out var bounds)) return null;
        var name = new StringBuilder(257);
        if (GetClassNameW(root, name, name.Capacity) <= 0) return null;
        var className = name.ToString();
        if (root != foreground && GetAncestor(root, 3) != GetAncestor(foreground, 3))
        {
            // A native popup menu can have its own root. Accept only the active app's
            // menu on the same GUI thread, never a non-owned floating window.
            var thread = GetWindowThreadProcessId(foreground, out _);
            var gui = new GuiThread { Size = (uint)Marshal.SizeOf<GuiThread>() };
            if (className != "#32768" || thread == 0 || GetWindowThreadProcessId(root, out _) != thread ||
                !GetGUIThreadInfo(thread, ref gui) || gui.MenuOwner == 0 || RootOf(gui.MenuOwner) != foreground)
                return null;
        }
        // Remove process-specific WPF/WinForms suffixes without reading the window title.
        if (className.StartsWith("HwndWrapper[", StringComparison.Ordinal)) className = "HwndWrapper";
        if (className.StartsWith("WindowsForms10.", StringComparison.Ordinal) && className.IndexOf(".app.", StringComparison.Ordinal) is > 0 and var offset)
            className = className[..offset];
        if (className is "Progman" or "WorkerW" or "Shell_TrayWnd" ||
            className.Any(ch => !(char.IsAsciiLetterOrDigit(ch) || "#._:+-$".Contains(ch)))) return null;
        return new TargetWindow(app, foreground, root, className, bounds);
    }

    public static TargetWindow Resolve(string path, string windowClass)
    {
        if (!AllowedPath(path)) throw Denied("Invalid");
        if (WindowsSession.Current != DesktopState.Ready) throw Denied("Unavailable");
        var front = Foreground;
        var app = Identity(Pid(front));
        if (app is null || !string.Equals(path, app.Path, StringComparison.OrdinalIgnoreCase)) throw Denied("Target");
        var matches = new List<TargetWindow>();
        EnumWindows((handle, _) =>
        {
            if (Pid(handle) == app.ProcessId && TryWindow(app, front, handle) is { } window && window.Class == windowClass)
                matches.Add(window);
            return true;
        }, 0);
        return matches.Count switch { 1 => matches[0], 0 => throw Denied("Target"), _ => throw Denied("Ambiguous") };
    }

    public static InvalidOperationException Denied(string reason) => new("Interaction." + reason);

    [StructLayout(LayoutKind.Sequential)]
    struct NativeRect { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    struct GuiThread
    {
        public uint Size, Flags;
        public nint Active, Focus, Capture, MenuOwner, MoveSize, Caret;
        public NativeRect CaretBounds;
    }

    delegate bool EnumCallback(nint handle, nint data);
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread, ref GuiThread info);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumCallback callback, nint data);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(nint handle);
    [DllImport("user32.dll")] static extern bool IsIconic(nint handle);
    [DllImport("user32.dll")] static extern nint GetAncestor(nint handle, uint flags);
    [DllImport("user32.dll")] static extern nint GetWindow(nint handle, uint command);
    [DllImport("user32.dll")] static extern bool GetWindowRect(nint handle, out NativeRect bounds);
    [DllImport("user32.dll")] static extern bool GetClientRect(nint handle, out NativeRect bounds);
    [DllImport("user32.dll")] static extern nint WindowFromPoint(Point point);
    [DllImport("user32.dll")] internal static extern nint WindowFromPhysicalPoint(Point point);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(nint handle, out int pid);
    [DllImport("user32.dll")] static extern nint GetForegroundWindow();
    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    static extern int GetClassNameW(nint handle, StringBuilder name, int capacity);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(nint hwnd, int attr, out int value, int length);
    [DllImport("kernel32.dll")] static extern bool ProcessIdToSessionId(int pid, out int id);
    [DllImport("kernel32.dll")] static extern SafeProcessHandle OpenProcess(uint access, bool inherit, int pid);
    [DllImport("kernel32.dll")] static extern bool GetProcessTimes(SafeProcessHandle process, out long created,
        out long exit, out long kernel, out long user);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    static extern bool QueryFullProcessImageNameW(SafeProcessHandle process, int flags, StringBuilder path, ref int length);
    [DllImport("advapi32.dll")] static extern bool OpenProcessToken(SafeProcessHandle process,
        uint access, out SafeAccessTokenHandle token);
    [DllImport("advapi32.dll")] static extern bool GetTokenInformation(SafeAccessTokenHandle token,
        int kind, out int data, int size, out int length);
}
