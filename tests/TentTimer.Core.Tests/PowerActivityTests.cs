using System.Text.Json.Nodes;
using TentTimer.Core;

namespace TentTimer.Core.Tests;

/// <summary>Use a fresh service and runner per callback, as Task Scheduler does. No OS power requests.</summary>
public sealed class PowerActivityTests : ISessionActivity, IActivityPrompt, IDisposable
{
    static readonly DateTimeOffset Due = new(2026, 12, 28, 7, 50, 0, TimeSpan.Zero);
    readonly DirectoryInfo directory = Directory.CreateTempSubdirectory("TentTimer-activity-");
    readonly FixedTime time = new(Due.AddMinutes(-1), TimeZoneInfo.Utc);
    readonly RecordingBackend backend = new();
    readonly RecordingPower power = new();
    readonly ListLog log = new();
    readonly List<PowerReminder> prompts = [];
    Schedule plan = new() { Name = "Power test", Action = PowerAction.Shutdown, Time = new(7, 50) };
    DesktopState state = DesktopState.Ready;
    TimeSpan? idle = TimeSpan.Zero;
    bool failSession, failIdle;
    int reads;
    Func<PowerReminder, PostponeDecision>? answer;

    DesktopState? nextSession;
    public DesktopState Session
    {
        get
        {
            if (failSession) throw new IOException("private text");
            var current = state;
            state = nextSession ?? state;
            return current;
        }
    }
    public TimeSpan IdleTime => TimeSpan.Zero;
    public TimeSpan? ReadIdleTime()
    {
        reads++;
        return failIdle ? throw new UnauthorizedAccessException("private text") : idle;
    }

    public PostponeDecision Ask(Schedule schedule, DateTimeOffset scheduledFor, PowerReminder reminder)
    {
        prompts.Add(reminder);
        time.Now += reminder.Duration;
        return answer?.Invoke(reminder) ?? reminder.OnTimeout(false);
    }

    ScheduleService Open() => new(new JsonScheduleStore(Path.Combine(directory.FullName, "plans.json")),
        new JsonHistoryStore(Path.Combine(directory.FullName, "history.json")), backend, time, log);

    void Arm(PowerAction action, bool once = false)
    {
        plan = plan with { Action = action, Recurrence = once ? Recurrence.Once(new(2026, 12, 28)) : Recurrence.Daily };
        Assert.Empty(Open().Save(plan));
    }

    RunRecord Fire(bool protect = true, int seconds = 60, DateTimeOffset? overrideDue = null)
    {
        // A Windows calendar keeps the original command when a later day fires.
        var anchor = backend.Registered[plan.Id];
        var due = overrideDue ?? anchor;
        time.Now = due;
        var args = ScheduleTrigger.Arguments(plan, anchor, !plan.Recurrence.IsOnce);
        Assert.True(ScheduleTrigger.TryParse(args.Split(' '), out var trigger));
        var runner = new ScheduledRunner(Open(), power, new FixedWakeVerifier(WakeCheck.Unknown),
            () => false, log, this, this, protect, TimeSpan.FromSeconds(120), reminderSeconds: seconds);
        Assert.True(runner.Run(trigger));
        // Gap detection can write an older miss after this callback's start time.
        return Assert.Single(Open().History(), row => row.ScheduleId == plan.Id && row.ScheduledFor == due);
    }

    [Theory]
    [InlineData(PowerAction.Shutdown, false)]
    [InlineData(PowerAction.Restart, false)]
    [InlineData(PowerAction.Shutdown, true)]
    [InlineData(PowerAction.Restart, true)]
    public void Automatic_retries_survive_restarts_and_history_cleanup_but_have_a_limit(PowerAction action, bool once)
    {
        Arm(action, once);
        for (var n = 1; n <= 3; n++)
        {
            Assert.Equal(RunOutcome.Postponed, Fire().Outcome);
            Assert.Equal(Due.AddMinutes(n * 11), backend.Registered[plan.Id]);
            Assert.False(prompts[^1].AtAutomaticLimit);
            Open().ClearPast();
            Open().ArmAll();
        }
        var skipped = Fire();
        Assert.Equal(RunOutcome.CancelledForToday, skipped.Outcome);
        Assert.Equal(ScheduledRunner.AutomaticLimitDetail, skipped.Detail);
        Assert.True(prompts[^1].AtAutomaticLimit);
        Assert.Contains(log.Lines, line => line.Contains("reason=AutomaticLimit") && line.Contains("automatic=3"));
        Assert.Empty(power.Calls);
        Assert.Equal(!once, Open().Find(plan.Id)!.Enabled);
        if (once) return;
        Assert.Equal(Due.AddDays(1), Open().NextRun(plan));
        Assert.Equal(RunOutcome.Postponed, Fire(overrideDue: Due.AddDays(1)).Outcome);
        Assert.False(prompts[^1].AtAutomaticLimit);
        Assert.Equal(Due.AddDays(1).AddMinutes(11), backend.Registered[plan.Id]);
    }

    [Theory]
    [InlineData(PowerAction.Shutdown)]
    [InlineData(PowerAction.Restart)]
    public void An_explicit_ten_minute_choice_resets_the_chain_and_a_later_lock_can_proceed(PowerAction action)
    {
        Arm(action);
        for (int i = 0; i < 3; i++) Fire();
        answer = _ => new(PostponeChoice.Postpone, TimeSpan.FromMinutes(10));
        Assert.Equal(RunOutcome.Postponed, Fire().Outcome);
        Assert.True(prompts[^1].AtAutomaticLimit);
        answer = null;
        Assert.Equal(RunOutcome.Postponed, Fire().Outcome);
        Assert.False(prompts[^1].AtAutomaticLimit);
        var before = reads;
        state = DesktopState.Locked;
        Assert.Equal(RunOutcome.Done, Fire().Outcome);
        Assert.Equal(before, reads);
        Assert.Equal(action.ToString(), Assert.Single(power.Calls));
    }

    [Theory]
    [InlineData(DesktopState.LoggedOut, false)]
    [InlineData(DesktopState.Unavailable, false)]
    [InlineData(DesktopState.Ready, true)]
    public void Unknown_sessions_are_not_locks_and_cannot_retry_indefinitely(DesktopState current, bool throws)
    {
        Arm(PowerAction.Restart);
        state = current;
        failSession = throws;
        for (int i = 0; i < 3; i++) Assert.Equal(RunOutcome.Postponed, Fire().Outcome);
        Assert.Equal(ScheduledRunner.AutomaticLimitDetail, Fire().Detail);
        Assert.Empty(prompts);
        Assert.Equal(0, reads);
        Assert.Empty(power.Calls);
        Assert.Contains(log.Lines, line => line.Contains("source=SessionUnavailable"));
        if (throws) Assert.Contains(log.Lines, line => line.Contains("error=IOException"));
        Assert.DoesNotContain(log.Lines, line => line.Contains("private text"));
    }

    [Theory]
    [InlineData(119, true)]
    [InlineData(120, false)]
    [InlineData(600, false)]
    [InlineData(-1, true)]
    [InlineData(-2, true)]
    public void Only_a_successful_idle_read_over_the_threshold_allows_a_timeout(int seconds, bool deferred)
    {
        Arm(PowerAction.Shutdown);
        failIdle = seconds == -2;
        idle = seconds < 0 ? null : TimeSpan.FromSeconds(seconds);
        Assert.Equal(deferred ? RunOutcome.Postponed : RunOutcome.Done, Fire().Outcome);
        Assert.Equal(deferred, Assert.Single(prompts).ActiveUse);
        Assert.Equal(deferred ? 0 : 1, power.Calls.Count);
        if (seconds < 0) Assert.Contains(log.Lines, line => line.Contains("idleSeconds=unavailable"));
        Assert.DoesNotContain(log.Lines, line => line.Contains("private text"));
    }

    [Theory]
    [InlineData(DesktopState.Locked, DesktopState.Ready, "Unlocked")]
    [InlineData(DesktopState.Locked, DesktopState.Unavailable, "SessionUnavailable")]
    [InlineData(DesktopState.Ready, DesktopState.Ready, "InputResumed")]
    [InlineData(DesktopState.Ready, DesktopState.LoggedOut, "SessionUnavailable")]
    public void A_countdown_is_not_consent_to_interrupt_new_activity(
        DesktopState start, DesktopState end, string reason)
    {
        state = start;
        idle = TimeSpan.FromMinutes(10);
        Arm(PowerAction.Restart);
        answer = reminder =>
        {
            state = end;
            idle = TimeSpan.Zero;
            return reminder.OnTimeout(false);
        };
        Assert.Equal(RunOutcome.Postponed, Fire().Outcome);
        Assert.Contains(log.Lines, line => line.Contains("source=" + reason));
        Assert.Empty(power.Calls);
    }

    [Theory]
    [InlineData(DecisionSource.Dismissed)]
    [InlineData(DecisionSource.DurationTimeout)]
    [InlineData(DecisionSource.PromptFailure)]
    public void Automatic_fallbacks_share_a_single_limit(DecisionSource source)
    {
        Arm(PowerAction.Restart);
        answer = _ => PostponeDecision.Defer(source);
        for (int i = 0; i < 3; i++) Fire();
        answer = null;
        Assert.Equal(ScheduledRunner.AutomaticLimitDetail, Fire().Detail);
        Assert.Empty(power.Calls);
    }

    [Fact]
    public void A_pending_retry_from_before_the_update_starts_with_a_fresh_budget()
    {
        Arm(PowerAction.Shutdown);
        Assert.Equal(RunOutcome.Postponed, Fire().Outcome);
        var path = Path.Combine(directory.FullName, "plans.json.runs", $"{plan.Id:N}.json");
        var checkpoint = JsonNode.Parse(File.ReadAllText(path))!.AsObject();
        Assert.True(checkpoint.Remove("AutomaticPostponements"));
        File.WriteAllText(path, checkpoint.ToJsonString());

        Open().ArmAll();
        for (var n = 0; n < 3; n++) Assert.Equal(RunOutcome.Postponed, Fire().Outcome);
        Assert.Equal(ScheduledRunner.AutomaticLimitDetail, Fire().Detail);
        Assert.Empty(power.Calls);
    }

    [Theory]
    [InlineData(PowerAction.Shutdown)]
    [InlineData(PowerAction.Restart)]
    public void The_last_retry_can_run_if_the_session_is_now_confirmed_locked(PowerAction action)
    {
        Arm(action);
        for (var n = 0; n < 3; n++) Assert.Equal(RunOutcome.Postponed, Fire().Outcome);
        state = DesktopState.Locked;
        failIdle = true;
        var before = reads;
        Assert.Equal(RunOutcome.Done, Fire().Outcome);
        Assert.True(prompts[^1].AtAutomaticLimit);
        Assert.False(prompts[^1].ActiveUse);
        Assert.Equal(before, reads);
        Assert.Equal(action.ToString(), Assert.Single(power.Calls));
    }

    [Fact]
    public void The_normal_calendar_does_not_inherit_a_missed_retry()
    {
        Arm(PowerAction.Restart);
        for (var n = 0; n < 3; n++) Assert.Equal(RunOutcome.Postponed, Fire().Outcome);
        Assert.Equal(RunOutcome.Postponed, Fire(overrideDue: Due.AddDays(1)).Outcome);
        Assert.False(prompts[^1].AtAutomaticLimit);
        var missed = Assert.Single(Open().History(), row => row.Outcome == RunOutcome.SkippedLate);
        Assert.Equal(Due.AddMinutes(33), missed.ScheduledFor);
        Assert.Equal(Due.AddDays(1).AddMinutes(11), backend.Registered[plan.Id]);
        Assert.Empty(power.Calls);
    }

    [Fact]
    public void A_zero_second_warning_still_rechecks_the_desktop_before_dispatch()
    {
        Arm(PowerAction.Shutdown);
        state = DesktopState.Locked;
        nextSession = DesktopState.Ready;
        Assert.Equal(ScheduledRunner.ActivityChangedDetail, Fire(seconds: 0).Detail);
        Assert.Empty(prompts);
        Assert.Empty(power.Calls);
    }

    [Theory]
    [InlineData(DesktopState.Ready, false)]
    [InlineData(DesktopState.Locked, true)]
    public void Zero_countdown_and_no_activity_check_need_no_prompt(DesktopState current, bool protect)
    {
        Arm(PowerAction.Restart);
        state = current;
        Assert.Equal(RunOutcome.Done, Fire(protect, 0).Outcome);
        Assert.Empty(prompts);
        Assert.Equal(0, reads);
        Assert.Equal("Restart", Assert.Single(power.Calls));
    }

    [Fact]
    public void Zero_countdown_still_protects_active_users_and_respects_proceed()
    {
        Arm(PowerAction.Shutdown);
        Assert.Equal(RunOutcome.Postponed, Fire(seconds: 0).Outcome);
        Assert.Equal(TimeSpan.FromMinutes(2), Assert.Single(prompts).Duration);
        answer = _ => new(PostponeChoice.Proceed);
        Assert.Equal(RunOutcome.Done, Fire(seconds: 0).Outcome);
        Assert.Equal("Shutdown", Assert.Single(power.Calls));
    }

    public void Dispose() => directory.Delete(true);
}
