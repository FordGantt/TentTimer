using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security.Principal;
using Microsoft.Win32.SafeHandles;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

internal interface IWakeTimers : IDisposable
{
    event Action? Fired;
    TimerEvidence Inspect(Guid id);
    ResumeRequest SetBackup(WakeSlot? next);
}

/// <summary>One process-owned absolute wake request. It never runs a preset or sends input.</summary>
internal sealed class WindowsWakeTimers(ILog log) : IWakeTimers
{
    sealed class WakeHandle : WaitHandle
    {
        public WakeHandle() => SafeWaitHandle = CreateWaitableTimerW(0, false, null);
    }

    WakeHandle? alarm;
    RegisteredWaitHandle? notification;
    WakeSlot? armed;
    public event Action? Fired;

    public ResumeRequest SetBackup(WakeSlot? next)
    {
        if (next == armed) return next.HasValue ? ResumeRequest.Accepted : ResumeRequest.Off;
        Cancel();
        if (next is not { } slot) return ResumeRequest.Off;
        try
        {
            alarm = new WakeHandle();
            var handle = alarm.SafeWaitHandle;
            if (handle.IsInvalid) throw new Win32Exception(Marshal.GetLastPInvokeError());
            // Windows normally prepares its primary WakeToRun several seconds early.
            // Keep one secondary request at the actual UTC instant, never a relative delay.
            var due = slot.Due.UtcDateTime.ToFileTimeUtc();
            var accepted = SetWaitableTimer(handle, ref due, 0, 0, 0, true);
            var error = Marshal.GetLastPInvokeError();
            var status = Interpret(accepted, error);
            if (status == ResumeRequest.Accepted)
            {
                // A missed power broadcast must not leave a relative .NET watchdog
                // asleep for the rest of its pre-suspend delay. The signal only
                // requests reconciliation, it is never proof of the wake source.
                armed = slot;
                notification = ThreadPool.RegisterWaitForSingleObject(alarm, (_, _) => Fired?.Invoke(),
                    null, Timeout.Infinite, executeOnlyOnce: true);
            }
            else
            {
                Cancel();
                log.Write($"Wake backup: id={slot.Id:N} state={status} win32={error}");
            }
            return status;
        }
        catch (Exception e) when (e is Win32Exception or ArgumentException or EntryPointNotFoundException
            or InvalidOperationException or NotSupportedException)
        {
            Cancel();
            log.Write($"Wake backup: id={slot.Id:N} failed code=0x{e.HResult:X8}");
            return ResumeRequest.Failed;
        }
    }

    // A successful call with ERROR_NOT_SUPPORTED arms a normal timer, not a wake timer.
    internal static ResumeRequest Interpret(bool success, int error) =>
        error == 50 ? ResumeRequest.Unsupported : success ? ResumeRequest.Accepted : ResumeRequest.Failed;

    void Cancel()
    {
        armed = null;
        notification?.Unregister(null);
        notification = null;
        if (alarm?.SafeWaitHandle is { IsInvalid: false, IsClosed: false } handle) CancelWaitableTimer(handle);
        alarm?.Dispose();
        alarm = null;
    }

    public void Dispose() => Cancel();

    public TimerEvidence Inspect(Guid id)
    {
        // /waketimers requires elevation. Never prompt for it, change policy or record
        // raw powercfg output (it includes names and paths from unrelated processes).
        using var identity = WindowsIdentity.GetCurrent();
        if (!new WindowsPrincipal(identity).IsInRole(WindowsBuiltInRole.Administrator))
            return TimerEvidence.AccessRequired;
        var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "powercfg.exe"), "/waketimers")
        {
            CreateNoWindow = true, UseShellExecute = false,
            RedirectStandardOutput = true, RedirectStandardError = true
        };
        using var process = Process.Start(start);
        if (process is null) return TimerEvidence.Unavailable;
        var stdout = process.StandardOutput.ReadToEndAsync();
        var stderr = process.StandardError.ReadToEndAsync();
        if (!process.WaitForExit(1800))
        {
            try { process.Kill(); } catch (InvalidOperationException) { }
            return TimerEvidence.Unavailable;
        }
        _ = stderr.GetAwaiter().GetResult();
        return Classify(id, process.ExitCode, stdout.GetAwaiter().GetResult());
    }

    internal static TimerEvidence Classify(Guid id, int exitCode, string output)
    {
        if (exitCode != 0 || string.IsNullOrWhiteSpace(output)) return TimerEvidence.Unavailable;
        var text = output.Replace("\0", "");
        var name = TaskXml.TaskName(id);
        return WindowsWakeVerifier.Match(text, name) == WakeCheck.WokeOnSchedule
            ? TimerEvidence.Listed : TimerEvidence.NotListed;
    }

    [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true, CharSet = CharSet.Unicode)]
    static extern SafeWaitHandle CreateWaitableTimerW(nint attributes, bool manualReset, string? name);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool SetWaitableTimer(SafeWaitHandle timer, ref long due, int period,
        nint completion, nint argument, bool resume);
    [DllImport("kernel32.dll")]
    static extern bool CancelWaitableTimer(SafeWaitHandle timer);
}
