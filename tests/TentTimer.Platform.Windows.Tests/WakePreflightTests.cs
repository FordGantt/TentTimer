using TentTimer.Core;
using TentTimer.Platform.Windows;

namespace TentTimer.Platform.Windows.Tests;

/// <summary>All OS dependencies, including timer arming, are replaced. No host sleep or wake.</summary>
public sealed class WakePreflightTests : IDisposable
{
    sealed class Clock : TimeProvider
    {
        public ManualTimer? Pending;
        public DateTimeOffset Instant = new(2026, 12, 21, 5, 0, 0, TimeSpan.Zero);
        public override DateTimeOffset GetUtcNow() => Instant;
        public override TimeZoneInfo LocalTimeZone => TimeZoneInfo.Utc;
        public override ITimer CreateTimer(TimerCallback call, object? state, TimeSpan first, TimeSpan period) =>
            Pending = new ManualTimer(call, state);

        public sealed class ManualTimer(TimerCallback callback, object? sender) : ITimer
        {
            public TimeSpan? Next;
            public void Deliver() { Next = null; callback(sender); }
            public bool Change(TimeSpan due, TimeSpan period) { Next = due; return true; }
            public void Dispose() => Next = null;
            public ValueTask DisposeAsync() { Dispose(); return ValueTask.CompletedTask; }
        }
    }

    sealed class TestPlatform : IWakeTimers, ICapabilityProbe, IScheduleBackend, IScheduleInspector, ILog
    {
        public readonly List<string> Log = [];
        public readonly Dictionary<Guid, ScheduleRegistration> Tasks = [];
        public WakeSlot? Backup;
        public bool Closed;
        public event Action? Fired;
        public void Signal() => Fired?.Invoke();
        public bool Reject;
        public bool DenyRead;
        public Action? DuringTimerRead;
        public ResumeRequest Request = ResumeRequest.Accepted;
        public TimerEvidence Evidence = TimerEvidence.AccessRequired;
        public PowerCapabilities Current = new(true, false, true, true, false, true) { RtcFromHibernate = true };

        public void Write(string message) => Log.Add(message);
        public PowerCapabilities Probe() => Current;
        public TimerEvidence Inspect(Guid id)
        {
            DuringTimerRead?.Invoke();
            return DenyRead ? throw new UnauthorizedAccessException() : Evidence;
        }
        public void Register(Schedule plan, DateTimeOffset at)
        {
            if (Reject) throw new UnauthorizedAccessException("private path must never be logged");
            ScheduleTrigger.TryParse(ScheduleTrigger.Arguments(plan, at, !plan.Recurrence.IsOnce).Split(' '), out var command);
            Tasks[plan.Id] = new(RegistrationState.Ready, command, at);
        }
        public void Unregister(Guid id) => Tasks.Remove(id);
        public ScheduleRegistration Inspect(Schedule plan) => Tasks.GetValueOrDefault(plan.Id) ?? new(RegistrationState.Missing);
        public ResumeRequest SetBackup(WakeSlot? next)
        {
            Backup = next;
            return next == null ? ResumeRequest.Off : Request;
        }
        public void Dispose() { Backup = null; Closed = true; }
    }

    readonly DirectoryInfo folder = Directory.CreateTempSubdirectory("TentTimer-Preflight-");
    readonly Clock time = new();
    readonly TestPlatform fake = new();
    readonly ScheduleService service;
    readonly WindowsScheduleMonitor monitor;
    readonly Schedule plan = new() { Action = PowerAction.Wake, Name = "Test", Time = new(7, 0),
        Recurrence = Recurrence.Once(new(2026, 12, 21)) };
    bool enabled = true;
    bool modern;
    int launches;
    ResumeEvidence? observed;

    public WakePreflightTests()
    {
        service = new(new JsonScheduleStore(Path.Combine(folder.FullName, "plans.json")),
            new JsonHistoryStore(Path.Combine(folder.FullName, "history.json")), fake, time, fake);
        monitor = new(service, fake, () => enabled, (_, _) => launches++, fake, fake, time, () => observed, () => modern);
    }

    [Fact]
    public void Native_sleep_uses_its_own_power_checks_and_a_mode_change_cancels_a_pending_request()
    {
        service.Save(plan);
        fake.Current = fake.Current with { Hibernate = false, RtcFromHibernate = false };
        Assert.Throws<InvalidOperationException>(monitor.PrepareSleep);
        modern = true;
        monitor.PrepareSleep();
        Assert.Equal(plan.Id, fake.Backup!.Value.Id);
        Assert.Contains(fake.Log, line => line.Contains("nativeSleep=True"));
        fake.DuringTimerRead = () => modern = false;
        Assert.Throws<InvalidOperationException>(monitor.PrepareSleep);
        Assert.Contains(fake.Log, line => line.Contains("reason=mode-changed"));
        Assert.Equal(0, launches);
    }

    [Fact]
    public void Alarm_signal_reschedules_a_paused_watchdog_without_immediate_or_duplicate_launch()
    {
        service.Save(plan);
        monitor.Start();
        var tick = time.Pending!;
        tick.Deliver();
        Assert.Equal(TimeSpan.FromMinutes(15), tick.Next);
        // Advance the wall clock across a suspension without firing a relative timer.
        time.Instant = time.Instant.AddHours(2);
        fake.Signal();
        Assert.Equal(TimeSpan.FromSeconds(1), tick.Next);
        time.Instant = time.Instant.AddSeconds(1);
        tick.Deliver();
        Assert.Equal(0, launches);
        Assert.Equal(TimeSpan.FromSeconds(24), tick.Next);
        time.Instant = time.Instant.AddSeconds(24);
        tick.Deliver();
        Assert.Equal(1, launches);
        fake.Signal();
        tick.Deliver();
        Assert.Equal(1, launches);
        monitor.Dispose();
        fake.Signal();
        Assert.Null(tick.Next);
    }

    [Fact]
    public void A_transient_failure_retries_then_returns_to_the_normal_cadence()
    {
        service.Save(plan);
        fake.Request = ResumeRequest.Failed;
        monitor.Start();
        var tick = time.Pending!;
        tick.Deliver();
        Assert.Equal(TimeSpan.FromMinutes(1), tick.Next);
        fake.Request = ResumeRequest.Accepted;
        time.Instant = time.Instant.AddMinutes(1);
        tick.Deliver();
        Assert.Equal(ResumeRequest.Accepted, monitor.Health.Backup);
        Assert.Equal(TimeSpan.FromMinutes(15), tick.Next);
    }

    [Fact]
    public void A_missed_one_shot_notifies_the_list_even_without_any_remaining_wake()
    {
        service.Save(plan);
        time.Instant = time.Instant.AddHours(3);
        observed = new(time.Instant.AddHours(-2), time.Instant, 5, 0, time.Instant.AddHours(-1).AddSeconds(-30), null);
        var updates = 0;
        monitor.Updated += () => updates++;
        monitor.Check("startup");
        Assert.Equal(WakeHealth.Empty, monitor.Health);
        Assert.Equal(1, updates);
        Assert.Equal(RunOutcome.SkippedLate, Assert.Single(service.History()).Outcome);
        Assert.Contains(fake.Log, l => l.Contains("wakeSourceType=0"));
        Assert.Contains(fake.Log, l => l.Contains("evidence=asleep-at-due,timer-near-due"));
        Assert.Equal(0, launches);
        monitor.Check("unlock");
        Assert.Equal(1, updates);
    }

    [Fact]
    public void On_time_resume_with_a_delayed_callback_keeps_the_existing_retry()
    {
        service.Save(plan);
        var due = time.Instant.AddHours(2);
        time.Instant = due.AddSeconds(80);
        observed = new(due.AddMinutes(-10), due.AddSeconds(8), 1, 0, null, null);
        monitor.Check("resume");
        monitor.Check("session");
        Assert.Empty(service.History());
        Assert.Equal(1, launches);
    }

    [Theory]
    [InlineData(false, 5, 79)]
    [InlineData(false, 5, 214)]
    [InlineData(true, 1, 214)]
    [InlineData(true, 5, 79)]
    public void A_verified_miss_preempts_the_retry_and_preserves_a_daily_calendar(bool repeating, int state, int seconds)
    {
        var item = repeating ? plan with { Recurrence = Recurrence.Daily, WakePresetId = Guid.NewGuid() } : plan;
        service.Save(item);
        var due = time.Instant.AddHours(2);
        time.Instant = due.AddSeconds(seconds + 1);
        observed = new(due.AddMinutes(-6), due.AddSeconds(seconds), state, 0, due.AddSeconds(-3), null);
        modern = state == 1;
        var report = monitor.Check("clock");
        Assert.Equal(1, report.MissedWakes);
        Assert.Equal(0, monitor.Check("resume").MissedWakes);
        Assert.Equal(0, monitor.Check("session").MissedWakes);
        Assert.Equal(0, launches);
        var record = Assert.Single(service.History());
        Assert.Equal(due, record.ScheduledFor);
        Assert.Equal(RunOutcome.SkippedLate, record.Outcome);
        Assert.Equal(nameof(WakeCheck.ResumedLate), record.Detail);
        var saved = service.Find(item.Id)!;
        Assert.Equal(repeating, saved.Enabled);
        Assert.Equal(item.WakePresetId, saved.WakePresetId);
        if (repeating)
        {
            Assert.Equal(due.AddDays(1), monitor.Health.Next!.Value.Due);
            Assert.Equal(item.Id, fake.Backup!.Value.Id);
            Assert.Equal(due.AddDays(1), fake.Backup.Value.Due);
        }
        else Assert.Null(fake.Backup);
    }

    [Fact]
    public void A_stale_deadline_does_not_delay_an_edit_when_the_resume_broadcast_was_lost()
    {
        service.Save(plan);
        monitor.Start();
        var tick = time.Pending!;
        tick.Deliver();
        Assert.NotNull(fake.Backup);
        time.Instant = time.Instant.AddHours(1);
        service.SetEnabled(plan.Id, false);
        Assert.Equal(TimeSpan.FromMilliseconds(150), tick.Next);
        tick.Deliver();
        Assert.Null(fake.Backup);
        Assert.Null(tick.Next);
    }

    [Fact]
    public void Changing_to_dry_run_while_querying_the_OS_cannot_leave_an_armed_timer()
    {
        service.Save(plan);
        fake.DuringTimerRead = () => enabled = false;
        monitor.Check("edit");
        Assert.Null(fake.Backup);
        Assert.Equal(ResumeRequest.Off, monitor.Health.Backup);
    }

    [Fact]
    public void Unelevated_preflight_reads_registration_and_tracks_the_earliest_enabled_timer_only()
    {
        var later = plan with { Id = Guid.NewGuid(), Time = new(8, 30) };
        service.Save(later);
        service.Save(plan);
        monitor.PrepareSleep();
        Assert.Equal(plan.Id, fake.Backup!.Value.Id);
        Assert.Equal(TimerEvidence.AccessRequired, monitor.Health.Evidence);
        Assert.Equal(ResumeRequest.Accepted, monitor.Health.Backup);
        Assert.Contains(fake.Log, line => line.Contains("preflight") && line.Contains("registered=Ready"));
        Assert.Contains(fake.Log, line => line.Contains("source=AC wakePolicy=enabled rtcS4=True"));
        Assert.Empty(service.SetEnabled(plan.Id, false));
        monitor.Check("edit");
        Assert.Equal(later.Id, fake.Backup!.Value.Id);
        service.Remove(later.Id);
        monitor.Check("edit");
        Assert.Null(fake.Backup);
        monitor.Dispose();
        Assert.True(fake.Closed);
        Assert.Equal(0, launches);
    }

    [Fact]
    public void A_change_during_the_timer_query_cannot_arm_a_stale_backup_or_allow_sleep()
    {
        service.Save(plan);
        fake.DuringTimerRead = () => service.Save(plan with { Time = new(8, 0) });
        Assert.Throws<InvalidOperationException>(monitor.PrepareSleep);
        Assert.Null(fake.Backup);
        fake.DuringTimerRead = null;
        monitor.PrepareSleep();
        Assert.Equal(8, fake.Backup!.Value.Due.Hour);
    }

    [Fact]
    public void Missing_registration_is_repaired_and_unrecoverable_failure_cancels_sleep()
    {
        service.Save(plan);
        fake.Tasks.Clear();
        monitor.PrepareSleep();
        Assert.Single(fake.Tasks);
        fake.Reject = true;
        fake.Tasks.Clear();
        Assert.Throws<InvalidOperationException>(monitor.PrepareSleep);
        Assert.Null(fake.Backup);
        Assert.True(monitor.Health.RepairFailed);
        Assert.DoesNotContain(fake.Log, line => line.Contains("private path"));
        Assert.Contains(fake.Log, line => line.Contains("UnauthorizedAccessException"));
        Assert.Equal(0, launches);
    }

    [Fact]
    public void Unknown_list_is_distinct_from_an_explicit_negative_and_never_causes_a_privilege_prompt()
    {
        service.Save(plan);
        fake.DenyRead = true;
        monitor.PrepareSleep();
        Assert.Equal(TimerEvidence.Unavailable, monitor.Health.Evidence);
        fake.DenyRead = false;
        fake.Evidence = TimerEvidence.NotListed;
        fake.Request = ResumeRequest.Unsupported;
        Assert.Throws<InvalidOperationException>(monitor.PrepareSleep);
        fake.Evidence = TimerEvidence.Listed;
        monitor.PrepareSleep();
        Assert.Equal(TimerEvidence.Listed, monitor.Health.Evidence);
    }

    [Fact]
    public void A_changed_power_supply_or_unsupported_RTC_stops_automatic_hibernation()
    {
        service.Save(plan);
        monitor.PrepareSleep();
        fake.Current = fake.Current with { OnAcPower = false };
        Assert.Throws<InvalidOperationException>(monitor.PrepareSleep);
        Assert.Contains(fake.Log, line => line.Contains("source=DC wakePolicy=disabled"));
        Assert.Null(fake.Backup);
        fake.Current = fake.Current with { OnAcPower = true, RtcFromHibernate = false };
        Assert.Throws<InvalidOperationException>(monitor.PrepareSleep);
        fake.Current = fake.Current with { S3Sleep = true };
        monitor.PrepareSleep();
        fake.Current = fake.Current with { ImportantTimersOnly = true };
        Assert.Throws<InvalidOperationException>(monitor.PrepareSleep);
    }

    [Fact]
    public void Dry_run_cancels_backup_and_never_starts_a_helper()
    {
        service.Save(plan);
        monitor.Check("edit");
        Assert.NotNull(fake.Backup);
        enabled = false;
        monitor.Check("mode");
        Assert.Null(fake.Backup);
        time.Instant = time.Instant.AddHours(2).AddSeconds(30);
        monitor.Check("watchdog");
        Assert.Equal(0, launches);
    }

    [Fact]
    public void Guard_does_not_start_sleep_on_the_edge_of_a_wake_or_when_a_worker_was_cancelled()
    {
        service.Save(plan);
        time.Instant = time.Instant.AddHours(2).AddSeconds(-30);
        var power = new CheckedSleepController(new DryRunPowerController(fake), monitor.PrepareSleep);
        Assert.Throws<InvalidOperationException>(power.Sleep);
        Assert.Contains(fake.Log, line => line.Contains("reason=imminent"));
        var active = true;
        var delayed = new CheckedSleepController(new DryRunPowerController(fake), () => active = false);
        delayed.HibernateIf(() => active);
        Assert.DoesNotContain(fake.Log, line => line.Contains("[dry-run]"));
        Assert.Empty(service.History());
    }

    public void Dispose()
    {
        monitor.Dispose();
        folder.Delete(true);
    }
}
