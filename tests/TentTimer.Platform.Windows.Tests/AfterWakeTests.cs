using TentTimer.Core;

namespace TentTimer.Platform.Windows.Tests;

/// <summary>Real JSON, triggers, deduplication, prompt and controller chain. All OS outputs are replaced.</summary>
public sealed class AfterWakeTests : IDisposable, ILog, IWakeVerifier, IScheduleBackend,
    IScheduleEffects, IActivityPrompt, IIdleTimeProvider
{
    sealed class Clock : TimeProvider
    {
        public DateTimeOffset Now = new(2026, 12, 22, 6, 30, 0, TimeSpan.Zero);
        public override DateTimeOffset GetUtcNow() => Now;
        public override TimeZoneInfo LocalTimeZone => TimeZoneInfo.Utc;
    }

    readonly Clock time = new();
    readonly DirectoryInfo root = Directory.CreateTempSubdirectory("TentTimer-AfterWake-");
    readonly Dictionary<Guid, ScheduleTrigger> tasks = [];
    readonly List<string> sent = [], logs = [];
    readonly List<bool> audit = [];
    readonly ScheduleService schedules;
    readonly ScheduledRunner runner;
    readonly IPowerController power;
    Schedule wake = new() { Name = "Start", Action = PowerAction.Wake, Time = new(7, 0), WakePresetId = Guid.NewGuid() };
    Schedule target = new() { Name = "End", Action = PowerAction.Shutdown, Time = new(7, 40), LockedRetryFor = PowerAction.Shutdown };
    DesktopState desktop = DesktopState.Locked;
    WakeCheck wakeCheck = WakeCheck.WokeOnSchedule;
    PostponeChoice decision = PostponeChoice.Proceed;
    int normalResult = 1271, retryResult, prompts, audits, presets, preflights, suspendError;
    bool simulate, liveEnabled = true;
    Action? duringRequest;
    Action? duringAudit;
    Func<PowerReminder, PostponeDecision>? answer;
    Func<WakeSlot, WakeCheck>? currentWake;
    bool noEvidence, failAcceptedLog;
    Func<WakeSlot, WakeCheck>? IWakeVerifier.CaptureLastResume() =>
        noEvidence ? null : currentWake ?? (slot => slot.Id == wake.Id ? wakeCheck : WakeCheck.OtherWakeSource);
    public TimeSpan IdleTime { get; set; } = TimeSpan.MaxValue;

    public AfterWakeTests()
    {
        schedules = new(new JsonScheduleStore(Path.Combine(root.FullName, "schedules.json")),
            new JsonHistoryStore(Path.Combine(root.FullName, "history.json")), this, time, this);
        var device = new WindowsPowerController(new(false, true, true, true, true, true), this)
        {
            SendPowerRequest = start =>
            {
                sent.Add(string.Join(" ", start.ArgumentList));
                duringRequest?.Invoke();
                return normalResult;
            },
            RequestLockedShutdown = restart => { sent.Add(restart ? "restart-self" : "force-self"); return retryResult; },
            Session = () => desktop,
            RequestDisplayOn = () => sent.Add("display"),
            RequestSuspend = hibernate =>
            {
                sent.Add(hibernate ? "S4" : "S3");
                return (suspendError == 0, suspendError);
            },
        };
        var marked = new MarkingPowerController(new SwitchingPowerController(() => simulate, device,
            new DryRunPowerController(this)), new SleepRequestMarker(Path.Combine(root.FullName, "marker"), time));
        power = new CheckedSleepController(marked, () => preflights++);
        runner = CreateRunner(this);
    }

    ScheduledRunner CreateRunner(IIdleTimeProvider activity) => new(schedules, power, this, () => simulate,
        this, activity, this, true, TimeSpan.FromSeconds(120), this, 60, () => liveEnabled);

    sealed class SessionProbe(Func<DesktopState> state) : ISessionActivity
    {
        public int Reads { get; private set; }
        public DesktopState Session => state();
        public TimeSpan IdleTime => TimeSpan.Zero;
        public TimeSpan? ReadIdleTime() { Reads++; return IdleTime; }
    }

    [Theory]
    [InlineData(PowerAction.Shutdown, true)]
    [InlineData(PowerAction.Restart, true)]
    [InlineData(PowerAction.Shutdown, false)]
    [InlineData(PowerAction.Restart, false)]
    public void Locked_wake_ignores_spurious_input_but_never_grants_a_retry(PowerAction action, bool approved)
    {
        target = target with { LockedRetryFor = approved ? action : null };
        var activity = new SessionProbe(() => desktop);
        var guarded = CreateRunner(activity);
        var trigger = WakeThen(action);
        answer = reminder =>
        {
            Assert.False(reminder.ActiveUse);
            Assert.Equal(TimeSpan.FromSeconds(60), reminder.Duration);
            return reminder.OnTimeout(false);
        };
        if (approved) Assert.True(guarded.Run(trigger));
        else Assert.Contains("1271", Assert.Throws<InvalidOperationException>(() => guarded.Run(trigger)).Message);
        Assert.True(guarded.Run(trigger)); // duplicate is consumed even after a refusal
        Assert.Equal(0, activity.Reads);
        Assert.Equal(1, prompts);
        Assert.Equal(1, audits);
        Assert.Equal(approved, Assert.Single(audit));
        Assert.Equal(action == PowerAction.Restart ? "/r /t 0" : "/s /t 0", sent[1]);
        Assert.Equal(approved ? 3 : 2, sent.Count);
        if (approved) Assert.Equal(action == PowerAction.Restart ? "restart-self" : "force-self", sent[2]);
        Assert.Contains(logs, line => line.Contains("session=Locked") && line.Contains("idleSeconds=skipped"));
    }

    [Theory]
    [InlineData(PowerAction.Shutdown)]
    [InlineData(PowerAction.Restart)]
    public void Unlock_during_application_scan_stops_even_the_normal_request(PowerAction action)
    {
        target = target with { LockedRetryFor = action };
        var trigger = WakeThen(action);
        var guarded = CreateRunner(new SessionProbe(() => desktop));
        answer = reminder => reminder.OnTimeout(false);
        duringAudit = () => desktop = DesktopState.Ready;
        Assert.True(guarded.Run(trigger));
        Assert.True(guarded.Run(trigger));
        Assert.Equal(new[] { "display" }, sent);
        Assert.False(Assert.Single(audit));
        Assert.Equal(ScheduledRunner.ActivityChangedDetail, schedules.History()[^1].Detail);
    }

    ScheduleTrigger WakeThen(PowerAction action = PowerAction.Shutdown, bool once = false)
    {
        if (once)
        {
            wake = wake with { Recurrence = Recurrence.Once(new(2026, 12, 22)) };
            target = target with { Recurrence = wake.Recurrence };
        }
        target = target with { Action = action };
        Assert.Empty(schedules.Save(wake));
        Assert.Empty(schedules.Save(target));
        time.Now = time.Now.AddMinutes(30);
        Assert.True(runner.Run(tasks[wake.Id]));
        time.Now = time.Now.AddMinutes(40);
        return tasks[target.Id];
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void Approved_locked_shutdown_retries_once_with_only_the_calling_session(bool once)
    {
        var trigger = WakeThen(once: once);
        Assert.Equal(1, presets);
        Assert.True(runner.Run(trigger));
        Assert.Equal(new[] { "display", "/s /t 0", "force-self" }, sent);
        Assert.Equal(0x0Au, LockedShutdown.Flags(false));
        Assert.Equal(1, prompts);
        Assert.Equal(1, audits);
        Assert.True(Assert.Single(audit));
        var result = Assert.Single(schedules.History(), r => r.ScheduleId == target.Id);
        Assert.Equal(RunOutcome.Done, result.Outcome);
        Assert.Equal(!once, schedules.Find(target.Id)!.Enabled);
        if (!once) Assert.True(runner.Run(trigger));
        Assert.Equal(3, sent.Count);
        Assert.Equal(2, schedules.History().Count);
        Assert.Contains(logs, l => l.Contains("1271"));
    }

    [Theory]
    [InlineData("ordinary")]
    [InlineData("unlocked")]
    [InlineData("secure")]
    [InlineData("logged-out")]
    [InlineData("other-wake")]
    [InlineData("awake")]
    [InlineData("unconfirmed")]
    [InlineData("no-history")]
    [InlineData("no-evidence")]
    [InlineData("expired-while-verifying")]
    [InlineData("unknown-session")]
    [InlineData("removed-wake")]
    [InlineData("revoked")]
    [InlineData("simulation-enabled")]
    [InlineData("unsigned")]
    [InlineData("permission")]
    [InlineData("superseded")]
    public void Lock_retry_is_denied_without_current_consent_and_a_matching_wake(string scenario)
    {
        if (scenario == "ordinary") target = target with { LockedRetryFor = null };
        if (scenario == "unconfirmed") wakeCheck = WakeCheck.Unknown;
        if (scenario == "awake") wakeCheck = WakeCheck.AlreadyAwake;
        if (scenario == "other-wake") wakeCheck = WakeCheck.OtherWakeSource;
        var trigger = WakeThen();
        switch (scenario)
        {
            case "unlocked": desktop = DesktopState.Ready; break;
            case "secure": desktop = DesktopState.Unavailable; break;
            case "logged-out": desktop = DesktopState.LoggedOut; break;
            case "no-history": schedules.ClearPast(); break;
            case "no-evidence": noEvidence = true; break;
            case "expired-while-verifying":
                currentWake = _ => { time.Now = time.Now.AddMinutes(7); return WakeCheck.WokeOnSchedule; };
                break;
            case "unknown-session": currentWake = _ => WakeCheck.Unknown; break;
            case "removed-wake": schedules.Remove(wake.Id); break;
            case "revoked": duringRequest = () => schedules.Save(target with { LockedRetryFor = null }); break;
            case "simulation-enabled": duringRequest = () => liveEnabled = false; break;
            case "unsigned": trigger = new(target.Id, time.Now); break;
            case "permission": normalResult = 5; break;
            case "superseded": schedules.Record(new() { ScheduleId = Guid.NewGuid(), Action = PowerAction.Sleep,
                Outcome = RunOutcome.Done, RanAt = time.Now.AddMinutes(-10) }); break;
        }
        var error = Assert.Throws<InvalidOperationException>(() => runner.Run(trigger));
        Assert.Contains($"({normalResult})", error.Message.Replace('（', '(').Replace('）', ')'));
        Assert.Equal(new[] { "display", "/s /t 0" }, sent);
        Assert.False(Assert.Single(audit));
        Assert.Equal(RunOutcome.Failed, Assert.Single(schedules.History(), r => r.ScheduleId == target.Id).Outcome);
    }

    [Theory]
    [InlineData(false, true)]
    [InlineData(true, true)]
    [InlineData(false, false)]
    [InlineData(true, false)]
    public void A_late_Windows_event_must_identify_the_original_wake(bool initialUnknown, bool matching)
    {
        if (initialUnknown) wakeCheck = WakeCheck.Unknown;
        var trigger = WakeThen();
        var at = trigger.Due!.Value.AddMinutes(-40);
        var resumed = at.AddSeconds(-26.268);
        var owner = TaskXml.TaskName(matching ? wake.Id : Guid.NewGuid());
        var xml = $"""
            <Event><EventData>
              <Data Name="SleepTime">{at.AddHours(-6):O}</Data>
              <Data Name="WakeTime">{resumed:O}</Data>
              <Data Name="WakeSourceType">8</Data>
              <Data Name="WakeTimerContext">SystemEventsBroker</Data>
              <Data Name="WakeSourceText">NT TASK\{owner}</Data>
            </EventData></Event>
            """;
        var evt = new ResumeEvidence.Observation(ResumeEvidence.Parse(xml, null), resumed, xml, null);
        currentWake = slot => WindowsWakeVerifier.CheckPriorWake(slot, evt, at.AddHours(-7));
        if (matching) Assert.True(runner.Run(trigger));
        else Assert.Throws<InvalidOperationException>(() => runner.Run(trigger));
        Assert.Equal(matching, sent.Contains("force-self"));
        Assert.Equal(matching, Assert.Single(audit));
        Assert.Equal(WakeCheck.Unknown, WindowsWakeVerifier.CheckPriorWake(new(wake.Id, at), evt, at.AddSeconds(1)));
        Assert.Equal(WakeCheck.Unknown, WindowsWakeVerifier.CheckPriorWake(new(wake.Id, at), evt, null));
        Assert.Equal(WakeCheck.Unknown, WindowsWakeVerifier.CheckPriorWake(new(wake.Id, at), null, null));
        Assert.Equal(WakeCheck.AlreadyAwake, currentWake(new(Guid.NewGuid(), at.AddMinutes(20))));
    }

    [Theory]
    [InlineData(PowerAction.Shutdown)]
    [InlineData(PowerAction.Restart)]
    public void A_second_wake_can_only_trace_back_to_an_actual_scheduled_resume(PowerAction action)
    {
        target = target with { LockedRetryFor = action };
        var trigger = WakeThen(action);
        var at = time.Now.AddMinutes(-40);
        var earlier = wake;
        var repeat = new Schedule { Action = PowerAction.Wake, Name = "Second", Time = new(7, 25) };
        // A second wake check can run outside the ten-minute live event window.
        time.Now = at.AddMinutes(5);
        Assert.Empty(schedules.Save(repeat));
        time.Now = at.AddMinutes(25);
        wakeCheck = WakeCheck.Unknown;
        Assert.True(runner.Run(tasks[repeat.Id]));
        var resume = at.AddSeconds(-26);
        var xml = $"""
            <Event><EventData>
              <Data Name="SleepTime">{at.AddHours(-6):O}</Data>
              <Data Name="WakeTime">{resume:O}</Data>
              <Data Name="WakeTimerContext">SystemEventsBroker</Data>
              <Data Name="WakeSourceText">NT TASK\{TaskXml.TaskName(earlier.Id)}</Data>
            </EventData></Event>
            """;
        var evt = new ResumeEvidence.Observation(ResumeEvidence.Parse(xml, null), resume, xml, null);
        currentWake = slot => WindowsWakeVerifier.CheckPriorWake(slot, evt, at.AddDays(-1));
        time.Now = at.AddMinutes(40);
        Assert.True(runner.Run(trigger));
        Assert.True(runner.Run(trigger));
        Assert.Equal(new[] { "display", "display", action == PowerAction.Restart ? "/r /t 0" : "/s /t 0",
            action == PowerAction.Restart ? "restart-self" : "force-self" }, sent);
        Assert.True(Assert.Single(audit));
        Assert.Equal(1, prompts);
        Assert.Equal(1, presets);
    }

    [Theory]
    [InlineData(0)]
    [InlineData(15)]
    [InlineData(40)]
    public void A_conflicting_plan_added_after_consent_disallows_the_retry(int minutes)
    {
        var trigger = WakeThen();
        var end = time.Now;
        time.Now = end.AddMinutes(-45);
        var extra = new Schedule { Action = PowerAction.Sleep, Name = "Conflict", Time = new(7, minutes) };
        Assert.Empty(schedules.Save(extra));
        time.Now = end;
        Assert.Throws<InvalidOperationException>(() => runner.Run(trigger));
        Assert.Equal(new[] { "display", "/s /t 0" }, sent);
        Assert.False(Assert.Single(audit));
    }

    [Fact]
    public void Windows_entry_points_are_present_without_requesting_any_power_transition()
    {
        if (!OperatingSystem.IsWindows()) return;
        var lib = System.Runtime.InteropServices.NativeLibrary.Load(Path.Combine(Environment.SystemDirectory, "advapi32.dll"));
        try
        {
            foreach (var symbol in new[] { "OpenProcessToken", "LookupPrivilegeValueW", "AdjustTokenPrivileges", "InitiateShutdownW" })
                Assert.True(System.Runtime.InteropServices.NativeLibrary.TryGetExport(lib, symbol, out _), symbol);
        }
        finally { System.Runtime.InteropServices.NativeLibrary.Free(lib); }
    }

    [Fact]
    public void Accepted_retry_is_not_reclassified_as_a_failure_if_logging_breaks()
    {
        failAcceptedLog = true;
        var trigger = WakeThen();
        Assert.True(runner.Run(trigger));
        Assert.True(runner.Run(trigger));
        Assert.Equal(new[] { "display", "/s /t 0", "force-self" }, sent);
        Assert.True(Assert.Single(audit));
        Assert.Equal(RunOutcome.Done, Assert.Single(schedules.History(), r => r.ScheduleId == target.Id).Outcome);
    }

    [Fact]
    public void Retry_failure_replaces_the_provisional_record_instead_of_reporting_success()
    {
        var trigger = WakeThen();
        retryResult = 1191; // ERROR_SHUTDOWN_USERS_LOGGED_ON
        Assert.Throws<InvalidOperationException>(() => runner.Run(trigger));
        Assert.False(Assert.Single(audit));
        var failure = Assert.Single(schedules.History(), r => r.ScheduleId == target.Id);
        Assert.Equal(RunOutcome.Failed, failure.Outcome);
        Assert.Contains("1191", failure.Detail);
        Assert.True(runner.Run(trigger));
        Assert.Equal(new[] { "display", "/s /t 0", "force-self" }, sent);
    }

    [Theory]
    [InlineData(PowerAction.Shutdown)]
    [InlineData(PowerAction.Restart)]
    public void An_accepted_normal_request_is_never_retried(PowerAction action)
    {
        normalResult = 0;
        Assert.True(runner.Run(WakeThen(action)));
        Assert.Equal(new[] { "display", action == PowerAction.Shutdown ? "/s /t 0" : "/r /t 0" }, sent);
        Assert.True(Assert.Single(audit));
        Assert.Equal(1, prompts);
    }

    [Fact]
    public void A_separately_approved_restart_never_shuts_down_instead()
    {
        target = target with { LockedRetryFor = PowerAction.Restart };
        var trigger = WakeThen(PowerAction.Restart);
        Assert.True(runner.Run(trigger));
        Assert.Equal(new[] { "display", "/r /t 0", "restart-self" }, sent);
        Assert.Equal(0x06u, LockedShutdown.Flags(true));
        Assert.True(Assert.Single(audit));
        Assert.Equal(1, prompts);
    }

    [Fact]
    public void A_locked_restart_can_be_refused_but_does_not_inherit_a_shutdown_grant()
    {
        var trigger = WakeThen(PowerAction.Restart);
        var ex = Assert.Throws<InvalidOperationException>(() => runner.Run(trigger));
        Assert.Contains("1271", ex.Message);
        Assert.Equal(new[] { "display", "/r /t 0" }, sent);
        Assert.False(Assert.Single(audit));
    }

    [Theory]
    [InlineData(PostponeChoice.CancelledForToday)]
    [InlineData(PostponeChoice.Postpone)]
    public void Cancellation_and_postponement_stop_before_any_power_request(PostponeChoice choice)
    {
        decision = choice;
        var trigger = WakeThen();
        Assert.True(runner.Run(trigger));
        Assert.True(runner.Run(trigger));
        Assert.Equal(new[] { "display" }, sent);
        Assert.Equal(0, audits);
        Assert.Equal(1, prompts);
        if (choice == PostponeChoice.Postpone)
        {
            time.Now = tasks[target.Id].Due!.Value;
            decision = PostponeChoice.Proceed;
            Assert.True(runner.Run(tasks[target.Id]));
            Assert.Equal(new[] { "display", "/s /t 0", "force-self" }, sent);
            Assert.Equal(2, prompts);
        }
    }

    [Fact]
    public void Dry_run_and_expired_slots_never_reach_the_real_controller()
    {
        var trigger = WakeThen();
        simulate = true;
        Assert.True(runner.Run(trigger));
        Assert.Equal(new[] { "display" }, sent);
        Assert.Equal(RunOutcome.DryRun, schedules.History()[^1].Outcome);
        simulate = false;
        time.Now = trigger.Due!.Value.AddDays(1).AddMinutes(6);
        Assert.True(runner.Run(trigger));
        Assert.Equal(RunOutcome.SkippedLate, schedules.History()[^1].Outcome);
        Assert.Equal(new[] { "display" }, sent);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void After_wake_sleep_uses_S3_and_propagates_only_the_suspend_result(bool rejected)
    {
        var trigger = WakeThen(PowerAction.Sleep);
        if (rejected)
        {
            suspendError = 1314;
            Assert.Throws<InvalidOperationException>(() => runner.Run(trigger));
            Assert.Equal(RunOutcome.Failed, schedules.History()[^1].Outcome);
            Assert.Contains("1314", schedules.History()[^1].Detail);
        }
        else
        {
            Assert.True(runner.Run(trigger));
            Assert.Equal(RunOutcome.Done, schedules.History()[^1].Outcome);
        }
        Assert.Equal(1, preflights);
        Assert.Equal(new[] { "display", "S3" }, sent);
        Assert.Empty(audit);
    }

    [Fact]
    public void A_second_wake_while_awake_records_the_actual_result_once()
    {
        var trigger = WakeThen(PowerAction.Wake);
        wakeCheck = WakeCheck.AlreadyAwake;
        Assert.True(runner.Run(trigger));
        Assert.True(runner.Run(trigger));
        Assert.Equal(new[] { "display", "display" }, sent);
        Assert.Equal(1, presets);
        Assert.Equal("The computer was already awake", schedules.History()[^1].Detail);
    }

    void IScheduleBackend.Register(Schedule schedule, DateTimeOffset runAt)
    {
        var args = ScheduleTrigger.Arguments(schedule, runAt, !schedule.Recurrence.IsOnce);
        Assert.True(ScheduleTrigger.TryParse(args.Split(' '), out var task));
        tasks[schedule.Id] = task;
    }

    void IScheduleBackend.Unregister(Guid scheduleId) => tasks.Remove(scheduleId);
    void ILog.Write(string message)
    {
        if (failAcceptedLog && message.StartsWith("Windows accepted", StringComparison.Ordinal))
            throw new IOException("Log temporarily unavailable");
        logs.Add(message);
    }
    public WakeCheck Check(Guid scheduleId) => wakeCheck;
    public Action<bool>? BeforePower(Schedule schedule, RunRecord record)
    {
        audits++;
        duringAudit?.Invoke();
        return audit.Add;
    }
    void IScheduleEffects.AfterWake(Schedule schedule, RunRecord record, WakeCheck check) => presets++;

    public PostponeDecision Ask(Schedule schedule, DateTimeOffset scheduledFor, PowerReminder reminder)
    {
        prompts++;
        time.Now += reminder.Duration;
        return answer?.Invoke(reminder) ?? new(decision);
    }

    public void Dispose() => root.Delete(true);
}
