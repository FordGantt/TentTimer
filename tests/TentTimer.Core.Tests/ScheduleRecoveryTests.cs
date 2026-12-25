using TentTimer.Core;

namespace TentTimer.Core.Tests;

public sealed class ScheduleRecoveryTests
{
    static readonly TimeSpan Offset = TimeSpan.FromHours(8);
    static readonly DateTimeOffset Monday = new(2026, 12, 21, 7, 0, 0, Offset);
    readonly FixedTime clock = new(Monday.AddHours(-6), TimeZoneInfo.FindSystemTimeZoneById("China Standard Time"));
    readonly MemoryStore store = new();
    readonly MemoryHistory history = new();
    readonly ListLog log = new();
    readonly CalendarBackend os = new();
    readonly RecordingPower power = new();
    readonly ScheduleService service;
    readonly Schedule morning = new() { Action = PowerAction.Wake, Name = "Morning", Time = new(7, 0),
        Recurrence = Recurrence.Once(new(2026, 12, 21)), WakePresetId = Guid.NewGuid() };
    readonly Schedule off = new() { Action = PowerAction.Shutdown, Name = "Off", Time = new(7, 40),
        Recurrence = Recurrence.Weekdays };

    public ScheduleRecoveryTests() => service = new(store, history, os, clock, log);

    ScheduledRunner Runner(IActivityPrompt? prompt = null) => new(service, power,
        new FixedWakeVerifier(WakeCheck.WokeOnSchedule), () => false, log,
        new FakeIdleTime { IdleTime = TimeSpan.Zero }, prompt ?? new ScriptedPrompt(), prompt != null, TimeSpan.FromMinutes(2));

    static ScheduleTrigger Command(Schedule plan, DateTimeOffset at, bool weekly = false)
    {
        Assert.True(ScheduleTrigger.TryParse(ScheduleTrigger.Arguments(plan, at, weekly).Split(' '), out var trigger));
        return trigger;
    }

    sealed class CalendarBackend : IScheduleBackend, IScheduleInspector
    {
        public readonly Dictionary<Guid, ScheduleRegistration> Jobs = [];
        public int Writes;
        public bool Reject;
        public Action? DuringRead;
        public Action? DuringWrite;
        public Action<Schedule>? BeforeRecoveryRead;
        public ScheduleRegistration InspectForRecovery(Schedule plan)
        {
            BeforeRecoveryRead?.Invoke(plan);
            return Inspect(plan);
        }
        public void Register(Schedule plan, DateTimeOffset at)
        {
            Writes++;
            if (!Reject) Jobs[plan.Id] = new(RegistrationState.Ready, Command(plan, at, !plan.Recurrence.IsOnce), at);
            DuringWrite?.Invoke();
        }
        public void Unregister(Guid id) => Jobs.Remove(id);
        public ScheduleRegistration Inspect(Schedule plan)
        {
            var found = Jobs.GetValueOrDefault(plan.Id) ?? new(RegistrationState.Missing);
            DuringRead?.Invoke();
            return found;
        }
    }

    [Fact]
    public void Startup_checks_each_enabled_plan_and_does_not_recreate_a_relocated_job()
    {
        Assert.Empty(service.Save(morning));
        Assert.Empty(service.Save(off));
        var jobs = os.Jobs.ToDictionary();
        os.Jobs.Clear();
        var before = os.Writes;
        os.BeforeRecoveryRead = plan => os.Jobs.Add(plan.Id, jobs[plan.Id]);
        var result = service.Reconcile("startup");
        Assert.Equal(2, result.Checked);
        Assert.Equal(0, result.Failed);
        Assert.Equal(2, os.Jobs.Count);
        Assert.Equal(before, os.Writes);
        Assert.Empty(power.Calls);
        Assert.Empty(history.Items);
    }

    sealed class DelayedPrompt(Action wait) : IActivityPrompt
    {
        public PostponeDecision Ask(Schedule schedule, DateTimeOffset due, PowerReminder reminder)
        {
            wait();
            return new(PostponeChoice.Proceed);
        }
    }

    [Fact]
    public void Registration_that_completes_just_after_due_does_not_silently_skip_a_day()
    {
        clock.Now = Monday.AddMinutes(39).AddSeconds(59);
        os.DuringWrite = () => clock.Now = clock.Now.AddSeconds(2);
        Assert.Empty(service.Save(off));
        Runner().Run(os.Jobs[off.Id].Trigger!.Value);
        Assert.Single(power.Calls);
        Assert.Equal(Monday.AddMinutes(40), Assert.Single(history.Items).ScheduledFor);
    }

    [Fact]
    public void An_eastward_zone_change_keeps_the_local_calendar_and_skips_a_stale_registration()
    {
        Assert.Empty(service.Save(off));
        var original = os.Jobs[off.Id].Trigger!.Value;
        var movedTime = new FixedTime(clock.Now, TimeZoneInfo.FindSystemTimeZoneById("Tokyo Standard Time"));
        var moved = new ScheduleService(store, history, os, movedTime, log);
        var due = Monday.AddMinutes(-20);
        Assert.Equal(1, moved.Reconcile("clock").Repaired);
        Assert.Equal(due, os.Jobs[off.Id].Next);
        movedTime.Now = due;
        var runner = new ScheduledRunner(moved, power, new FixedWakeVerifier(WakeCheck.Unknown), () => false,
            log, new FakeIdleTime(), new ScriptedPrompt(), false, TimeSpan.Zero);
        runner.Run(os.Jobs[off.Id].Trigger!.Value);
        movedTime.Now = due.AddHours(1);
        runner.Run(original);
        Assert.Single(power.Calls);
        Assert.Equal(due, Assert.Single(history.Items).ScheduledFor);
    }

    [Fact]
    public void A_power_confirmation_left_open_over_sleep_cannot_start_an_expired_action()
    {
        service.Save(off);
        clock.Now = Monday.AddMinutes(40);
        Runner(new DelayedPrompt(() => clock.Now = clock.Now.AddHours(2))).Run(os.Jobs[off.Id].Trigger!.Value);
        Assert.Empty(power.Calls);
        Assert.Equal(RunOutcome.SkippedLate, Assert.Single(history.Items).Outcome);
        Assert.Equal(Monday.AddMinutes(40), Assert.Single(service.Overview(), x => x.Kind == EntryKind.Past).When);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void Recovery_cannot_overwrite_a_plan_deleted_or_moved_during_inspection(bool delete)
    {
        service.Save(off);
        os.Jobs.Clear();
        os.DuringRead = () =>
        {
            if (delete) service.Remove(off.Id);
            else Assert.Empty(service.Save(off with { Time = new(9, 0) }));
        };
        var report = service.Reconcile("unlock");
        Assert.Equal(0, report.Repaired);
        if (delete) Assert.Empty(os.Jobs);
        else Assert.Equal(Monday.AddHours(2), os.Jobs[off.Id].Next);
        Assert.Empty(history.Items);
    }

    [Fact]
    public void A_delayed_command_cannot_replay_a_task_just_paused_and_resumed_for_tomorrow()
    {
        service.Save(off);
        var original = os.Jobs[off.Id].Trigger!.Value;
        clock.Now = Monday.AddMinutes(41);
        Assert.Empty(service.SetEnabled(off.Id, false));
        Assert.Empty(service.SetEnabled(off.Id, true));
        Runner().Run(original);
        Runner().Run(Command(off, Monday.AddMinutes(40)));
        Assert.Empty(power.Calls);
        Assert.Empty(history.Items);
        Assert.Equal(Monday.AddDays(1).AddMinutes(40), os.Jobs[off.Id].Next);
    }

    [Fact]
    public void Several_missed_workdays_record_once_skip_weekend_and_do_not_erase_todays_run()
    {
        service.Save(off);
        clock.Now = Monday.AddDays(7);
        var expected = clock.Now.AddMinutes(40);
        os.Jobs[off.Id] = os.Jobs[off.Id] with { Next = expected };
        var report = service.Reconcile("startup");
        Assert.Equal(5, report.Missed);
        Assert.Equal(0, report.Repaired);
        Assert.Equal(0, service.Reconcile("watchdog").Missed);
        Assert.All(history.Items, r => Assert.True(r.ScheduledFor!.Value.DayOfWeek is not (DayOfWeek.Saturday or DayOfWeek.Sunday)));
        Assert.Empty(power.Calls);
        clock.Now = expected;
        Runner().Run(os.Jobs[off.Id].Trigger!.Value);
        Assert.Single(power.Calls);
    }

    [Fact]
    public void A_missing_one_shot_is_recorded_but_never_fabricates_a_wake()
    {
        store.Save([morning]);
        clock.Now = Monday.AddSeconds(40);
        var retries = 0;
        service.Reconcile("resume", (_, _) => retries++);
        clock.Now = Monday.AddMinutes(6);
        var result = service.Reconcile("late", (_, _) => retries++);
        Assert.Equal(0, retries);
        Assert.Equal(Monday, result.LastMissedWake);
        Assert.False(Assert.Single(store.Items).Enabled);
        Assert.Empty(os.Jobs);
    }

    [Fact]
    public void Overnight_incident_migrates_old_one_shots_and_only_rearms_the_weekday_calendar()
    {
        store.Save([morning, off]);
        foreach (var item in new[] { morning, off })
            os.Jobs[item.Id] = new(RegistrationState.Ready, Command(item, item == morning ? Monday : Monday.AddMinutes(40)),
                null, unchecked((int)0x800710E0));
        clock.Now = Monday.AddHours(2).AddMinutes(17).AddSeconds(25);
        var report = service.Reconcile("resume", (_, _) => Assert.Fail("no late launch"));
        Assert.Equal(2, report.Missed);
        Assert.Equal(1, report.MissedWakes);
        Assert.Equal(1, report.Repaired);
        Assert.Equal(0, report.Failed);
        Assert.Equal(Monday.AddDays(1).AddMinutes(40), os.Jobs[off.Id].Next);
        Assert.True(os.Jobs[off.Id].Trigger!.Value.Weekly);
        Assert.False(service.Find(morning.Id)!.Enabled);
        Assert.All(history.Items, r => Assert.Equal(RunOutcome.SkippedLate, r.Outcome));
        Assert.Contains(log.Lines, l => l.Contains("800710E0"));
        Assert.Contains(log.Lines, l => l.Contains("due=2026-12-21T07:00:00.0000000+08:00") &&
            l.Contains("detected=2026-12-21T09:17:25.0000000+08:00"));
        Assert.Equal(0, service.Reconcile("unlock").Missed);
        service.ClearPast();
        Assert.Equal(0, service.Reconcile("restart").Missed);
        Assert.Empty(history.Items);
        Assert.Equal(1, os.Writes);
        Assert.Empty(power.Calls);
    }

    [Theory]
    [InlineData(PowerAction.Shutdown)]
    [InlineData(PowerAction.Restart)]
    [InlineData(PowerAction.Sleep)]
    public void Recovery_never_replays_a_power_action_even_within_the_wake_grace(PowerAction action)
    {
        var plan = off with { Action = action };
        Assert.Empty(service.Save(plan));
        clock.Now = Monday.AddMinutes(41);
        var count = 0;
        service.Reconcile("resume", (_, _) => count++);
        Assert.Equal(0, count);
        Assert.Empty(history.Items);
        clock.Now = Monday.AddMinutes(46);
        Assert.Equal(1, service.Reconcile("watchdog", (_, _) => count++).Missed);
        Assert.Equal(0, count);
        Assert.Equal(Monday.AddDays(1).AddMinutes(40), os.Jobs[plan.Id].Next);
    }

    [Fact]
    public void Calendar_survives_missed_monday_with_the_tray_closed_and_deduplicates_tuesday()
    {
        Assert.Empty(service.Save(off));
        var command = os.Jobs[off.Id].Trigger!.Value;
        clock.Now = Monday.AddDays(1).AddMinutes(40);
        Assert.True(Runner().Run(command));
        Assert.True(Runner().Run(command));
        Assert.Single(power.Calls);
        Assert.Equal(Monday.AddMinutes(40), Assert.Single(history.Items, r => r.Outcome == RunOutcome.SkippedLate).ScheduledFor);
        Assert.Equal(clock.Now, Assert.Single(history.Items, r => r.Outcome == RunOutcome.Done).ScheduledFor);
        Assert.Equal(1, os.Writes);
        clock.Now = clock.Now.AddDays(1);
        Runner().Run(command);
        Assert.Equal(2, power.Calls.Count);
        Assert.Equal(3, history.Items.Count);
    }

    [Fact]
    public void A_calendar_retry_is_not_a_new_daily_time_and_cannot_be_replayed_after_edit()
    {
        Assert.Empty(service.Save(off));
        var command = os.Jobs[off.Id].Trigger!.Value;
        clock.Now = Monday.AddMinutes(40);
        Runner(new ScriptedPrompt(new PostponeDecision(PostponeChoice.Postpone, TimeSpan.FromMinutes(10)))).Run(command);
        var retry = os.Jobs[off.Id].Trigger!.Value;
        clock.Now = Monday.AddMinutes(47);
        service.Reconcile("resume");
        Assert.Equal(Monday.AddMinutes(50), os.Jobs[off.Id].Next);
        clock.Now = Monday.AddMinutes(50);
        Runner().Run(retry);
        Assert.Single(power.Calls);
        clock.Now = Monday.AddDays(1).AddMinutes(40);
        Runner().Run(retry);
        Assert.Equal(2, power.Calls.Count);
        Assert.Empty(service.Save(off with { Time = new(10, 0) }));
        clock.Now = clock.Now.AddDays(1);
        Runner().Run(retry);
        Assert.Equal(2, power.Calls.Count);
    }

    [Fact]
    public void Wake_fallback_allows_one_stamped_attempt_across_resume_unlock_and_a_late_scheduler()
    {
        Assert.Empty(service.Save(morning));
        clock.Now = Monday.AddSeconds(5);
        var sent = new List<ScheduleTrigger>();
        void Retry(Schedule plan, DateTimeOffset at) => sent.Add(Command(plan, at));
        service.Reconcile("resume", Retry);
        Assert.Empty(sent);
        clock.Now = Monday.AddSeconds(26);
        service.Reconcile("tick", Retry);
        new ScheduleService(store, history, os, clock, log).Reconcile("restart", Retry);
        var trigger = Assert.Single(sent);
        Runner().Run(trigger);
        Runner().Run(os.Jobs[morning.Id].Trigger!.Value);
        Assert.Equal("TurnDisplayOn", Assert.Single(power.Calls));
        Assert.Single(history.Items);
    }

    [Theory]
    [InlineData(RegistrationState.Running)]
    [InlineData(RegistrationState.Unknown)]
    [InlineData(RegistrationState.Disabled)]
    public void Never_overwrites_a_pending_or_unverifiable_registration(RegistrationState state)
    {
        Assert.Empty(service.Save(morning));
        os.Jobs[morning.Id] = os.Jobs[morning.Id] with { State = state };
        clock.Now = Monday.AddSeconds(45);
        var attempts = 0;
        service.Reconcile("unlock", (_, _) => attempts++);
        Assert.Equal(0, attempts);
        Assert.Equal(1, os.Writes);
        Assert.Empty(history.Items);
    }

    [Fact]
    public void Repairs_missing_timer_but_does_not_report_success_without_readback()
    {
        Assert.Empty(service.Save(morning));
        os.Jobs.Clear();
        os.Reject = true;
        Assert.Equal(1, service.Reconcile("watchdog").Failed);
        os.Reject = false;
        var repaired = service.Reconcile("watchdog");
        Assert.Equal(1, repaired.Repaired);
        Assert.Equal(Monday, repaired.NextWake!.Value.Due);
        Assert.Equal(RegistrationState.Ready, repaired.WakeState);
        Assert.Empty(service.SetEnabled(morning.Id, false));
        Assert.Null(service.Reconcile("pause").NextWake);
        Assert.Empty(os.Jobs);
    }

    [Fact]
    public void A_stamped_wake_much_too_late_does_not_turn_on_the_display_or_start_a_preset()
    {
        service.Save(morning);
        clock.Now = Monday.AddMinutes(6);
        Runner().Run(Command(morning, Monday));
        Assert.Empty(power.Calls);
        Assert.Equal(RunOutcome.SkippedLate, Assert.Single(history.Items).Outcome);
    }
}
