using System.Diagnostics;
using Microsoft.Win32;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>
/// The tray owns a single reschedulable check. Windows retains the actual calendar.
/// No work on a power-broadcast thread and no short polling loop while the PC is idle.
/// </summary>
public sealed class WindowsScheduleMonitor : IDisposable
{
    readonly ScheduleService schedules;
    readonly ICapabilityProbe probe;
    readonly IWakeTimers timers;
    readonly Func<bool> enabled;
    readonly Func<bool> nativeSleep;
    readonly Func<ResumeEvidence?> readResume;
    readonly Action<Schedule, DateTimeOffset> submit;
    readonly ILog log;
    readonly TimeProvider time;
    readonly ITimer timer;
    readonly object work = new();
    readonly object gate = new();
    bool started, resumePending;
    volatile bool disposed;
    DateTimeOffset? queued;
    string request = "watchdog";
    WakeHealth health = WakeHealth.Empty;
    public WakeHealth Health => Volatile.Read(ref health);
    public event Action? Updated;

    public WindowsScheduleMonitor(ScheduleService schedules, ICapabilityProbe probe, Func<bool> enabled,
        string exe, ILog log, Func<bool>? useModernStandby = null) : this(schedules, probe, enabled, (plan, at) =>
    {
        if (plan.Action != PowerAction.Wake) throw new InvalidOperationException();
        using var helper = Process.Start(new ProcessStartInfo(exe, ScheduleTrigger.Arguments(plan, at, !plan.Recurrence.IsOnce))
            { UseShellExecute = false, CreateNoWindow = true }) ?? throw new InvalidOperationException();
    }, new WindowsWakeTimers(log), log, TimeProvider.System, ResumeEvidence.Read, useModernStandby) { }

    internal WindowsScheduleMonitor(ScheduleService schedules, ICapabilityProbe probe, Func<bool> enabled,
        Action<Schedule, DateTimeOffset> submit, IWakeTimers timers, ILog log, TimeProvider time,
        Func<ResumeEvidence?>? readResume = null, Func<bool>? useModernStandby = null)
    {
        this.schedules = schedules;
        this.probe = probe;
        this.enabled = enabled;
        nativeSleep = useModernStandby ?? (() => false);
        this.readResume = readResume ?? (() => null);
        this.submit = submit;
        this.timers = timers;
        this.log = log;
        this.time = time;
        timer = time.CreateTimer(_ => Tick(), null, Timeout.InfiniteTimeSpan, Timeout.InfiniteTimeSpan);
    }

    public void Start()
    {
        ObjectDisposedException.ThrowIf(disposed, this);
        if (started) return;
        started = true;
        schedules.Changed += Refresh;
        timers.Fired += TimerFired;
        try
        {
            SystemEvents.PowerModeChanged += PowerChanged;
            SystemEvents.SessionSwitch += SessionChanged;
            SystemEvents.TimeChanged += ClockChanged;
        }
        catch (Exception e) { TraceFailure("notifications", e); }
        Queue("startup", TimeSpan.Zero);
    }

    void PowerChanged(object sender, PowerModeChangedEventArgs e)
    {
        if (e.Mode == PowerModes.Resume) Queue("resume", TimeSpan.FromSeconds(2));
        else if (e.Mode == PowerModes.StatusChange) Queue("power", TimeSpan.FromSeconds(1));
    }

    void SessionChanged(object sender, SessionSwitchEventArgs e)
    {
        if (e.Reason is SessionSwitchReason.SessionUnlock or SessionSwitchReason.SessionLogon
            or SessionSwitchReason.ConsoleConnect or SessionSwitchReason.RemoteConnect)
            Queue("session", TimeSpan.FromSeconds(1));
    }

    void ClockChanged(object? sender, EventArgs e) => Queue("clock", TimeSpan.FromSeconds(1));
    void TimerFired() => Queue("signal", TimeSpan.FromSeconds(1));
    public void Refresh() => Queue("edit", TimeSpan.FromMilliseconds(150));

    void Queue(string reason, TimeSpan delay)
    {
        lock (gate)
        {
            if (disposed || !started) return;
            resumePending |= reason == "resume";
            var now = time.GetUtcNow();
            // A relative timer may have stopped counting during suspend. A stale
            // wall-clock deadline must not suppress an unlock/edit after resume.
            if (queued > now && queued <= now + delay && reason is not ("resume" or "clock" or "signal")) return;
            queued = now + delay;
            request = reason;
            timer.Change(delay, Timeout.InfiniteTimeSpan);
        }
    }

    void Tick()
    {
        string reason;
        lock (gate)
        {
            if (disposed) return;
            reason = resumePending ? "resume" : request;
            resumePending = false;
            queued = null;
        }
        try
        {
            lock (work)
            {
                if (disposed) return;
                var report = Check(reason);
                var now = time.GetUtcNow();
                if (report.Checked == 0) return; // edits and OS notifications restart monitoring
                var review = report.ReviewAt ?? now.AddMinutes(15);
                var delay = Math.Clamp((review - now).TotalSeconds, 1, 900);
                if (Health.Backup == ResumeRequest.Failed || Health.Evidence == TimerEvidence.NotListed)
                    delay = Math.Min(delay, 60);
                Queue("watchdog", TimeSpan.FromSeconds(delay));
            }
        }
        catch (Exception e)
        {
            TraceFailure(reason, e);
            lock (work)
            {
                if (disposed) return;
                Invalidate();
            }
            Queue("retry", TimeSpan.FromMinutes(1));
        }
    }

    void Invalidate()
    {
        try { timers.SetBackup(null); } catch (Exception error) { TraceFailure("cancel", error); }
        Publish(WakeHealth.Empty with { RepairFailed = true });
    }

    // Synchronous only on a TentTimer sleep worker, never from a general resume callback.
    public void PrepareSleep()
    {
        lock (work)
        {
            ObjectDisposedException.ThrowIf(disposed, this);
            if (!schedules.HasPendingWake) return;
            var modern = nativeSleep();
            RecoveryReport report;
            try { report = Check("preflight", true); }
            catch (Exception error)
            {
                TraceFailure("preflight", error);
                Invalidate();
                Queue("retry", TimeSpan.FromMinutes(1));
                throw new InvalidOperationException(UiText.Get("WakeRepairFailed"), error);
            }
            var current = Health;
            InvalidOperationException Reject(string reason, string key)
            {
                Write($"Wake preflight: sleep cancelled reason={reason} due={current.Next?.Due:O}");
                return new InvalidOperationException(UiText.Get(key));
            }
            if (current.Next is not { } slot || report.Failed != 0 || current.Registration != RegistrationState.Ready)
                throw Reject("registration", "WakeRepairFailed");
            if (slot.Due - time.GetUtcNow() < TimeSpan.FromSeconds(45))
                throw Reject("imminent", "WakeTooClose");
            if (nativeSleep() != modern) throw Reject("mode-changed", "WakePreflightFailed");
            if (!enabled() || !Permitted(probe.Probe(), modern))
                throw Reject("power-policy", "WakePreflightFailed");
            if (disposed || !schedules.IsNextWake(slot))
                throw Reject("plan-changed", "WakeRepairFailed");
            if (current.Evidence != TimerEvidence.Listed && current.Backup != ResumeRequest.Accepted)
                throw Reject("no-timer-evidence", "WakePreflightFailed");
        }
    }

    internal static bool Permitted(PowerCapabilities caps, bool useModernStandby = false) =>
        caps is { WakeTimersKnown: true, SupplyKnown: true, SleepSupportKnown: true, ImportantTimersOnly: false }
        && (caps.OnAcPower ? caps.WakeTimersOnAc : caps.WakeTimersOnBattery)
        && (caps.S3Sleep || useModernStandby && SleepPolicy.SupportsModernStandby(caps)
            || caps.Hibernate && caps.RtcFromHibernate != false);

    ResumeEvidence? RecentResume()
    {
        try
        {
            var facts = readResume();
            var now = time.GetUtcNow();
            return facts is not null && facts.Resume <= now && now - facts.Resume < TimeSpan.FromHours(24)
                ? facts : null;
        }
        catch (Exception e) { TraceFailure("resume evidence", e); return null; }
    }

    internal RecoveryReport Check(string reason, bool preflight = false)
    {
        var real = enabled();
        var modern = nativeSleep();
        // Read at most once per pass, and only for a missed slot or a resume notification.
        var resume = new Lazy<ResumeEvidence?>(RecentResume, LazyThreadSafetyMode.None);
        var result = schedules.Reconcile(reason, !preflight && real ? submit : null, preflight,
            real ? () => resume.Value?.Interval : null);
        var corrected = 0;
        if (reason is "startup" or "resume" or "session" || result.Missed > 0)
        {
            try
            {
                if (resume.Value is { } facts)
                {
                    Write($"Windows resume: {facts}");
                    corrected = schedules.CorrectLateWakeHistory(facts.Interval);
                    if (result.LastMissedWake is { } due)
                        Write($"Wake missed: due={TimeZoneInfo.ConvertTime(due, time.LocalTimeZone):O} evidence={facts.Relate(due)}");
                }
                else if (result.MissedWakes > 0) Write("Wake missed: no recent resume evidence");
            }
            catch (Exception e) { TraceFailure("resume evidence", e); }
        }

        var next = result.NextWake;
        var evidence = TimerEvidence.Unchecked;
        var backup = ResumeRequest.Off;
        var allowed = false;
        PowerCapabilities? caps = null;
        if (next is { } wake)
        {
            try { allowed = Permitted(caps = probe.Probe(), modern); }
            catch (Exception e) { TraceFailure("policy", e); }
            if (result.WakeState == RegistrationState.Ready)
            {
                try { evidence = timers.Inspect(wake.Id); }
                catch (Exception e) { evidence = TimerEvidence.Unavailable; TraceFailure("timer list", e); }
            }
        }
        // powercfg can take long enough for an edit, a pause or another runner to win.
        // Recheck without the task lease before handing a wake request to Windows.
        var changed = next is { } prior && !schedules.IsNextWake(prior);
        if (changed)
        {
            Write("Wake audit: pending wake changed during verification");
            next = null;
            Refresh();
        }
        var arm = !disposed && real && allowed && result.WakeState == RegistrationState.Ready && next != null && enabled();
        try { backup = timers.SetBackup(arm ? next : null); }
        catch (Exception e) { backup = ResumeRequest.Failed; TraceFailure("secondary", e); }
        var issues = result.Failed + (changed ? 1 : 0);
        var status = new WakeHealth(next, changed ? RegistrationState.Unknown : result.WakeState,
            changed ? TimerEvidence.Unchecked : evidence, backup, issues > 0);
        if (preflight || reason != "watchdog" && result.Checked > 0 ||
            result.Repaired + result.Missed + result.Failed > 0 || status != Health)
            Write($"Wake audit: reason={reason} checked={result.Checked} repaired={result.Repaired} " +
                $"missed={result.Missed} issues={issues} id={next?.Id:N} due={next?.Due:O} " +
                $"registered={status.Registration} policy={(next == null ? "none" : allowed ? "allowed" : "restricted")} " +
                $"timer={status.Evidence} backup={backup}{PowerDetails(caps)} nativeSleep={modern}");
        Publish(status, result.Missed != 0 || corrected > 0);
        return result;
    }

    static string PowerDetails(PowerCapabilities? caps)
    {
        if (caps is null) return "";
        var source = !caps.SupplyKnown ? "unknown" : caps.OnAcPower ? "AC" : "DC";
        var policy = !caps.WakeTimersKnown || !caps.SupplyKnown ? "unknown" :
            caps.ImportantTimersOnly ? "important-only" :
            (caps.OnAcPower ? caps.WakeTimersOnAc : caps.WakeTimersOnBattery) ? "enabled" : "disabled";
        return $" source={source} wakePolicy={policy} rtcS4={caps.RtcFromHibernate?.ToString() ?? "unknown"}";
    }

    void Publish(WakeHealth status, bool historyChanged = false)
    {
        if (Interlocked.Exchange(ref health, status) == status && !historyChanged) return;
        try { Updated?.Invoke(); }
        catch (Exception e) { TraceFailure("status", e); }
    }

    void TraceFailure(string stage, Exception error) =>
        Write($"Wake audit: {stage} failed ({error.GetType().Name}, 0x{error.HResult:X8})");

    void Write(string message)
    {
        try { log.Write(message); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Trace.WriteLine(e.GetType().Name); }
    }

    public void Dispose()
    {
        lock (gate)
        {
            if (disposed) return;
            disposed = true;
            timer.Dispose();
        }
        if (started)
        {
            schedules.Changed -= Refresh;
            timers.Fired -= TimerFired;
            SystemEvents.PowerModeChanged -= PowerChanged;
            SystemEvents.SessionSwitch -= SessionChanged;
            SystemEvents.TimeChanged -= ClockChanged;
        }
        lock (work) timers.Dispose();
    }
}
