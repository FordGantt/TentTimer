using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>Storage is scoped to the signed-in Windows user. No Windows secret is collected by the application.</summary>
public sealed class WindowsAutomationVault : IAutomationVault
{
    public byte[] Protect(byte[] plain) => ProtectedData.Protect(plain, null, DataProtectionScope.CurrentUser);
    public byte[] Unprotect(byte[] stored) => ProtectedData.Unprotect(stored, null, DataProtectionScope.CurrentUser);
}

public sealed class WindowsAutomation(Func<bool>? stillAllowed = null, bool allowLocked = false) : IAutomationDesktop
{
    public DesktopState State => WindowsSession.Current;

    // Work on a pool thread so a delayed file association never freezes the emergency stop button.
    public Task ExecuteAsync(AutomationStep step, CancellationToken cancellation) =>
        Task.Run(() => ExecuteCoreAsync(step, cancellation), cancellation);

    async Task ExecuteCoreAsync(AutomationStep step, CancellationToken token)
    {
        if (step.Validate() is { } invalid) throw new StepException(invalid);
        try
        {
            bool mayHaveActed = false;
            void Guard(bool dispatch = false)
            {
                token.ThrowIfCancellationRequested();
                if (dispatch && stillAllowed?.Invoke() == false) throw new StepException("Changed");
                if (!WakeAccess.CanExecute(step, State, allowLocked))
                    throw new StepException(mayHaveActed ? "SessionStop" : "SessionChanged", uncertain: mayHaveActed);
                token.ThrowIfCancellationRequested();
                if (dispatch) mayHaveActed = true;
            }
            Guard();
            if (step.Kind is not (StepKind.Website or StepKind.Launch))
            {
                var root = Path.GetPathRoot(step.Target);
                if (root is null || new DriveInfo(root).DriveType is not (DriveType.Fixed or DriveType.Removable))
                    throw new StepException("BadPath");
                if (!(step.Kind == StepKind.OpenFolder ? Directory.Exists(step.Target) : File.Exists(step.Target)))
                    throw new StepException("NotFound");
            }
            switch (step.Kind)
            {
                case StepKind.Launch:
                    DispatchLaunch(step, () => Guard(dispatch: true),
                        launch => { using var process = launch.Start(step.Arguments, step.RunInBackground); });
                    break;
                case StepKind.Website:
                case StepKind.OpenFile:
                case StepKind.OpenFolder:
                    Guard(dispatch: true);
                    // The Shell can return null when an existing application accepts the document.
                    Process.Start(new ProcessStartInfo(step.Target) { UseShellExecute = true, Verb = "open" })?.Dispose();
                    break;
                case StepKind.WaitForWindow:
                case StepKind.Focus:
                    while (true)
                    {
                        Guard();
                        var (window, app) = FindWindowFor(step.Target, step.Kind == StepKind.Focus, token);
                        if (window != 0)
                        {
                            if (step.Kind == StepKind.WaitForWindow) return;
                            if (app is null) throw new StepException("FocusDenied");
                            void VerifyTarget()
                            {
                                Guard(dispatch: true);
                                if (!IsWindowVisible(window) || !app.Same(PointerScope.Identity(PointerScope.Pid(window))))
                                    throw new StepException("FocusDenied");
                            }
                            await WindowFocus.RequestAsync(VerifyTarget,
                                () => GetForegroundWindow() == window && !WindowProbe.IsIconic(window),
                                () =>
                                {
                                    if (WindowProbe.IsIconic(window)) ShowWindowAsync(window, 9);
                                    if (GetForegroundWindow() != window) SetForegroundWindow(window);
                                },
                                () => WindowFocus.AskProvider(window, app.ProcessId, VerifyTarget),
                                token).ConfigureAwait(false);
                            return;
                        }
                        await Task.Delay(300, token).ConfigureAwait(false);
                    }
                case StepKind.Pointer:
                    Guard(dispatch: true);
                    try { await WindowsPointerPlayer.PlayAsync(step.Target, step.Pointer!, token).ConfigureAwait(false); }
                    catch (InvalidOperationException e) when (e.Message is "Interaction.Unavailable" or "Interaction.Invalid"
                        or "Interaction.Target" or "Interaction.Restricted" or "Interaction.Control" or "Interaction.Busy"
                        or "Interaction.Ambiguous") { throw new StepException(e.Message); }
                    break;
                default: throw new StepException("InvalidStep");
            }
        }
        catch (Exception e) when (e is Win32Exception or IOException or InvalidOperationException or
            ArgumentException or UnauthorizedAccessException or NotSupportedException)
        {
            throw new StepException("OpenFailed");
        }
    }

    // The file and directory handles remain open through the last revocation check and process creation.
    internal static void DispatchLaunch(AutomationStep step, Action recheck, Action<WindowsLaunchSecurity.OpenedLaunch> start)
    {
        if (step.Kind != StepKind.Launch || step.LaunchIdentity is not { } identity)
            throw new StepException("LaunchReview");
        using var launch = WindowsLaunchSecurity.Open(step.Target, identity);
        recheck();
        start(launch);
    }

    // WaitForInputIdle is process-wide, can succeed on an unrelated thread, and can fail for
    // console-hosted GUIs with an active window. Check each eligible window's message loop.
    static (nint Window, RecorderApplication? App) FindWindowFor(string file, bool unique, CancellationToken token)
    {
        var fullPath = Path.GetFullPath(file);
        var candidates = Process.GetProcessesByName(Path.GetFileNameWithoutExtension(file));
        var eligible = new Dictionary<int, RecorderApplication>();
        try
        {
            foreach (var process in candidates)
            {
                token.ThrowIfCancellationRequested();
                try
                {
                    var app = PointerScope.Identity(process.Id);
                    if (app is null || !string.Equals(app.Path, fullPath, StringComparison.OrdinalIgnoreCase) ||
                        process.HasExited) continue;
                    eligible[process.Id] = app;
                }
                catch (Exception e) when (e is InvalidOperationException or Win32Exception or NotSupportedException) { }
            }
            if (eligible.Count == 0) return default;
            var matches = new List<(nint Window, RecorderApplication App)>();
            if (!EnumWindows((handle, _) =>
            {
                if (token.IsCancellationRequested) return false;
                if (eligible.TryGetValue(PointerScope.Pid(handle), out var app) && IsWindowVisible(handle) &&
                    GetWindow(handle, 4) == 0 && DwmGetWindowAttribute(handle, 14, out var cloaked, sizeof(int)) == 0 &&
                    cloaked == 0) matches.Add((handle, app));
                return true;
            }, 0)) return default;
            return SelectReadyWindow(matches, unique, GetForegroundWindow(), Probe, token);
        }
        finally { foreach (var process in candidates) process.Dispose(); }
    }

    static ApplicationStatus Probe(nint window, RecorderApplication app)
    {
        if (PointerScope.Pid(window) != app.ProcessId) return ApplicationStatus.Unknown;
        var result = WindowProbe.Status(window);
        return IsWindowVisible(window) && app.Same(PointerScope.Identity(PointerScope.Pid(window)))
            ? result : ApplicationStatus.Unknown;
    }

    internal static (nint Window, RecorderApplication? App) SelectReadyWindow(
        IReadOnlyList<(nint Window, RecorderApplication App)> matches, bool unique, nint foreground,
        Func<nint, RecorderApplication, ApplicationStatus> probe, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        // A temporarily hung window is still a candidate. Never use its unresponsiveness
        // as permission to focus another document.
        var needForeground = unique && matches.Count > 1;
        if (needForeground && !matches.Any(m => m.Window == foreground))
            throw new StepException("Interaction.Ambiguous");
        foreach (var match in matches)
        {
            if (needForeground && match.Window != foreground) continue;
            var state = probe(match.Window, match.App);
            token.ThrowIfCancellationRequested();
            if (state is ApplicationStatus.Running or ApplicationStatus.Minimized) return match;
        }
        return default;
    }

    delegate bool EnumCallback(nint handle, nint data);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumCallback callback, nint data);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(nint handle);
    [DllImport("user32.dll")] static extern nint GetWindow(nint handle, uint command);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(nint handle, uint attribute, out int value, int size);
    [DllImport("user32.dll")] static extern bool ShowWindowAsync(nint hwnd, int command);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(nint hwnd);
    [DllImport("user32.dll")] static extern nint GetForegroundWindow();
}
