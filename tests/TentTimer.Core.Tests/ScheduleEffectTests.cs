namespace TentTimer.Core.Tests;

public sealed class ScheduleEffectTests
{
    static readonly DateTimeOffset Now = new(2026, 12, 20, 17, 0, 0, TimeSpan.Zero);
    readonly Effects effects = new();
    readonly RecordingPower power = new();
    readonly MemoryStore store = new();
    readonly MemoryHistory history = new();
    readonly ListLog log = new();

    ScheduledRunner Start(Schedule schedule, PostponeChoice decision = PostponeChoice.Proceed, IPowerController? controller = null)
    {
        store.Items.Add(schedule);
        var service = new ScheduleService(store, history, new RecordingBackend(), new FixedTime(Now, TimeZoneInfo.Utc), log);
        return new(service, controller ?? power, new FixedWakeVerifier(WakeCheck.WokeOnSchedule), () => true, log,
            new FakeIdleTime { IdleTime = TimeSpan.Zero }, new ScriptedPrompt(new PostponeDecision(decision)),
            true, TimeSpan.FromSeconds(30), effects);
    }

    [Theory]
    [InlineData(PowerAction.Shutdown)]
    [InlineData(PowerAction.Restart)]
    public void Audit_runs_after_activity_decision_before_power_and_reports_outcome(PowerAction action)
    {
        var item = new Schedule { Action = action, Name = "End" };
        effects.Check = () => Assert.Empty(power.Calls);
        Assert.True(Start(item).Run(item.Id, Now));
        Assert.Equal(item.Id, effects.Record?.ScheduleId);
        Assert.Equal(action, effects.Record?.Action);
        Assert.Equal(RunOutcome.DryRun, effects.Record?.Outcome);
        Assert.True(effects.Accepted);
        Assert.Equal(action.ToString(), Assert.Single(power.Calls));
    }

    [Theory]
    [InlineData(PostponeChoice.CancelledForToday, 0)]
    [InlineData(PostponeChoice.Postpone, 0)]
    [InlineData(PostponeChoice.Proceed, -6)]
    public void Prompt_skip_or_late_run_does_not_inspect_apps(PostponeChoice choice, int delta)
    {
        var item = new Schedule { Action = PowerAction.Shutdown };
        Assert.True(Start(item, choice).Run(item.Id, Now.AddMinutes(delta)));
        Assert.Empty(power.Calls);
        Assert.Null(effects.Record);
    }

    [Fact]
    public void Failure_at_power_boundary_reaches_audit_and_history()
    {
        var item = new Schedule { Action = PowerAction.Restart };
        Assert.Throws<InvalidOperationException>(() => Start(item, controller: new RejectPower()).Run(item.Id, Now));
        Assert.False(effects.Accepted);
        Assert.Equal(RunOutcome.Failed, Assert.Single(history.Items).Outcome);
    }

    [Fact]
    public void Broken_audit_cannot_cancel_the_original_schedule()
    {
        var item = new Schedule { Action = PowerAction.Shutdown };
        effects.Check = () => throw new IOException("storage");
        Assert.True(Start(item).Run(item.Id, Now));
        Assert.Equal("Shutdown", Assert.Single(power.Calls));
    }

    [Fact]
    public void Wake_effect_uses_original_snapshot_after_one_shot_is_disabled()
    {
        var item = new Schedule
        {
            Action = PowerAction.Wake, Time = new(17, 0), Recurrence = Recurrence.Once(DateOnly.FromDateTime(Now.Date)),
            WakePresetId = Guid.NewGuid()
        };
        effects.Check = () => Assert.Equal("TurnDisplayOn", Assert.Single(power.Calls));
        Assert.True(Start(item).Run(item.Id, Now));
        Assert.False(Assert.Single(store.Items).Enabled);
        Assert.Equal(item, effects.Woken);
        Assert.Equal(WakeCheck.WokeOnSchedule, effects.Source);
        Assert.Null(effects.Accepted);
        Assert.Equal(Now, effects.Record!.ScheduledFor);
        Assert.Equal(RunOutcome.DryRun, effects.Record.Outcome);
    }

    [Theory]
    [InlineData(PowerAction.Wake)]
    [InlineData(PowerAction.Sleep)]
    public void Unbound_and_sleep_requests_start_no_automation(PowerAction action)
    {
        var item = new Schedule { Action = action };
        Assert.True(Start(item).Run(item.Id, Now));
        Assert.Null(effects.Record);
        Assert.Null(effects.Woken);
    }

    sealed class Effects : IScheduleEffects
    {
        public Action? Check;
        public RunRecord? Record;
        public bool? Accepted;
        public Schedule? Woken;
        public WakeCheck? Source;
        public Action<bool>? BeforePower(Schedule schedule, RunRecord record)
        {
            Check?.Invoke();
            Record = record;
            return value => Accepted = value;
        }
        public void AfterWake(Schedule schedule, RunRecord record, WakeCheck check)
        {
            Check?.Invoke();
            Woken = schedule;
            Record = record;
            Source = check;
        }
    }

    sealed class RejectPower : IPowerController
    {
        public void Restart() => throw new InvalidOperationException();
        public void Shutdown() => throw new NotSupportedException();
        public void Sleep() => throw new NotSupportedException();
        public void Hibernate() => throw new NotSupportedException();
        public void TurnDisplayOn() => throw new NotSupportedException();
    }
}
