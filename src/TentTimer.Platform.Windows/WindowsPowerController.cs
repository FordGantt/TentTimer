using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using TentTimer.Core;
using static TentTimer.Platform.Windows.NativeMethods;

namespace TentTimer.Platform.Windows;

public sealed class WindowsPowerController(PowerCapabilities capabilities, ILog log,
    Func<bool>? useModernStandby = null) : IPowerController
{
    internal Func<bool, (bool Accepted, int Error)> RequestSuspend { get; init; } = Request;

    internal Func<ProcessStartInfo, int> SendPowerRequest { get; init; } = Execute;
    internal Func<DesktopState> Session { get; init; } = () => WindowsSession.Current;
    internal Func<bool, int> RequestLockedShutdown { get; init; } = LockedShutdown.Request;

    public void Shutdown() => RunShutdownExe(restart: false);
    public void Shutdown(Func<bool> allowLockedRetry) => RunShutdownExe(restart: false, allowLockedRetry);

    public void Restart() => RunShutdownExe(restart: true);
    public void Restart(Func<bool> allowLockedRetry) => RunShutdownExe(restart: true, allowLockedRetry);

    public void Sleep()
    {
        if (!capabilities.SleepSupportKnown) throw new InvalidOperationException(UiText.Get("WakeCheckUnavailable"));
        if (capabilities.S3Sleep) Suspend(hibernate: false);
        else if (useModernStandby?.Invoke() == true && SleepPolicy.SupportsModernStandby(capabilities))
        {
            // Request native sleep, leaving wake events enabled. Only Windows can
            // decide the resulting power state. Never retry as hibernation on failure.
            Suspend(hibernate: false);
        }
        else Hibernate();
    }

    public void Hibernate()
    {
        if (!capabilities.SleepSupportKnown) throw new InvalidOperationException(UiText.Get("WakeCheckUnavailable"));
        if (!capabilities.Hibernate) throw new InvalidOperationException(UiText.Get("NoHibernate"));
        Suspend(hibernate: true);
    }

    // ES_DISPLAY_REQUIRED alone does not end Modern Standby after a timer wake.
    internal Action RequestDisplayOn { get; init; } = () => PostMessage(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER, -1);

    public void TurnDisplayOn()
    {
        RequestDisplayOn();
        log.Write("Display on requested");
    }

    void Suspend(bool hibernate)
    {
        log.Write(hibernate ? "Hibernating" : capabilities.S3Sleep ? "Sleeping" :
            "Native sleep requested (Modern Standby, final state selected by Windows)");
        // ScheduledRunner must be able to replace the tentative Done record with Failed.
        var (accepted, error) = RequestSuspend(hibernate);
        CheckSuspendResult(accepted, error);
    }

    static (bool Accepted, int Error) Request(bool hibernate)
    {
        var accepted = SetSuspendState(hibernate, false, false);
        return (accepted, Marshal.GetLastWin32Error());
    }

    internal static void CheckSuspendResult(bool accepted, int error)
    {
        if (accepted) return;
        const int errorNotSupported = 50;
        var reason = new Win32Exception(error == 0 ? errorNotSupported : error);
        throw new InvalidOperationException($"{UiText.Get("Sleep")} · {reason.Message} ({reason.NativeErrorCode})", reason);
    }

    // The shared reminder owns the delay and cancellation. Never use /f (all sessions)
    // or a non-zero /t (implies /f) even on a plan which permits the scoped retry.
    internal static ProcessStartInfo PowerRequest(bool restart) =>
        new(Path.Combine(Environment.SystemDirectory, "shutdown.exe"))
        {
            CreateNoWindow = true, UseShellExecute = false,
            ArgumentList = { restart ? "/r" : "/s", "/t", "0" },
        };

    static int Execute(ProcessStartInfo start)
    {
        using var request = Process.Start(start) ?? throw new InvalidOperationException("Could not start shutdown.exe");
        request.WaitForExit();
        return request.ExitCode;
    }

    void RunShutdownExe(bool restart, Func<bool>? allowLockedRetry = null)
    {
        var action = restart ? "restart" : "shutdown";
        log.Write($"Requesting {action}");
        int code = SendPowerRequest(PowerRequest(restart));
        if (code == 0) return;
        log.Write($"Windows rejected {action}: {code} ({new Win32Exception(code).Message})");
        if (code == LockedShutdown.MachineLocked && allowLockedRetry is not null)
        {
            // Never treat a blank screen, secure desktop, disconnected session or a stale prompt as consent.
            if (allowLockedRetry() && Session() == DesktopState.Locked)
            {
                log.Write($"Approved wake/{action} pair: retrying once for the locked originating session");
                code = RequestLockedShutdown(restart);
                if (code == 0)
                {
                    // The OS has accepted the action. Losing a log write cannot reverse that result.
                    try { log.Write($"Windows accepted the locked-session {action} request"); }
                    catch (Exception e) when (e is IOException or UnauthorizedAccessException)
                    {
                        Trace.WriteLine(e.Message);
                    }
                    return;
                }
                log.Write($"Locked-session {action} rejected: {code} ({new Win32Exception(code).Message})");
            }
            else log.Write($"Locked {action} retry skipped: session, wake evidence or authorization no longer valid");
        }

        var reason = new Win32Exception(code);
        var detail = code == LockedShutdown.MachineLocked
            ? UiText.Get(restart ? "LockedRestartFailed" : "LockedShutdownFailed")
            : $"{reason.Message} ({code})";
        throw new InvalidOperationException(detail, reason);
    }
}
