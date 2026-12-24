namespace TentTimer.Core.Tests;

public sealed class ScheduleTriggerTests
{
    static readonly DateTimeOffset Due = new(2026, 12, 20, 8, 0, 0, TimeSpan.Zero);
    readonly FixedTime time = new(Due, TimeZoneInfo.Utc);
    readonly MemoryStore store = new();
    readonly MemoryHistory history = new();
    readonly RecordingBackend backend = new();
    readonly RecordingPower power = new();
    readonly ListLog log = new();
    readonly Schedule original = new()
    {
        Name = "Morning", Action = PowerAction.Wake, Time = new(8, 0),
        Recurrence = Recurrence.Once(new(2026, 12, 20)), WakePresetId = Guid.NewGuid()
    };

    static ScheduleTrigger Parse(Schedule item, DateTimeOffset due)
    {
        Assert.True(ScheduleTrigger.TryParse(ScheduleTrigger.Arguments(item, due).Split(' '), out var trigger));
        return trigger;
    }

    bool Run(Schedule item, ScheduleTrigger trigger, bool dry = false, ScriptedPrompt? prompt = null)
    {
        if (store.Items.Count == 0) store.Items.Add(item);
        var service = new ScheduleService(store, history, backend, time, log);
        var runner = new ScheduledRunner(service, power, new FixedWakeVerifier(WakeCheck.WokeOnSchedule),
            () => dry, log, new FakeIdleTime { IdleTime = TimeSpan.Zero }, prompt ?? new ScriptedPrompt(),
            prompt is not null, TimeSpan.FromMinutes(2));
        return runner.Run(trigger.ScheduleId, trigger.Due, trigger.Plan);
    }

    [Fact]
    public void Only_migration_reads_legacy_registrations_and_malformed_commands_never_downgrade()
    {
        var id = original.Id.ToString();
        Assert.False(ScheduleTrigger.TryParse(["--run", id], out _));
        Assert.True(ScheduleTrigger.TryReadRegistration(["--run", id], out var oldest));
        Assert.Equal(new ScheduleTrigger(original.Id, null), oldest);
        var seconds = Due.ToUnixTimeSeconds().ToString(System.Globalization.CultureInfo.InvariantCulture);
        Assert.False(ScheduleTrigger.TryParse(["--run", id, "--at", seconds], out _));
        Assert.True(ScheduleTrigger.TryReadRegistration(["--run", id, "--at", seconds], out var old));
        Assert.Equal(new ScheduleTrigger(original.Id, Due), old);
        string[][] invalid =
        [
            ["--run"], ["--run", "invalid"], ["--run", id, "--at"], ["--run", id, "--at", "soon"],
            ["--run", id, "--at", "9223372036854775807"], ["--run", id, "--plan", new string('A', 64)],
            ["--run", id, "--at", seconds, "--plan"], ["--run", id, "--at", seconds, "--plan", "bad"],
            ["--run", id, "--at", seconds, "--plan", new string('G', 64)],
            ["--run", id, "--at", seconds, "--plan", new string('A', 64), "extra"],
        ];
        foreach (var args in invalid) Assert.False(ScheduleTrigger.TryParse(args, out _));
    }

    [Fact]
    public void Stamp_uses_the_actual_instant_and_full_plan_but_not_display_names_or_day_order()
    {
        var a = original with { Recurrence = Recurrence.Daily };
        var b = a with { Name = "Renamed", Recurrence = new() { Days = a.Recurrence.Days.Reverse().ToArray() } };
        var trigger = Parse(a, Due);
        Assert.Equal(trigger, Parse(b, Due.ToOffset(TimeSpan.FromHours(8))));
        Assert.NotEqual(trigger.Plan, Parse(a, Due.AddSeconds(1)).Plan);
        Assert.DoesNotContain(a.Name, ScheduleTrigger.Arguments(a, Due));
        Assert.DoesNotContain(a.WakePresetId!.Value.ToString(), ScheduleTrigger.Arguments(a, Due));
        foreach (var replacement in new[]
        {
            a with { Time = new(8, 1) }, a with { Recurrence = Recurrence.Weekdays },
            a with { Recurrence = original.Recurrence }, a with { WakePresetId = Guid.NewGuid() },
            a with { Id = Guid.NewGuid() }, a with { Action = PowerAction.Restart, WakePresetId = null }
        }) Assert.NotEqual(trigger.Plan, Parse(replacement, Due).Plan);
    }

    [Theory]
    [InlineData(PowerAction.Shutdown)]
    [InlineData(PowerAction.Restart)]
    [InlineData(PowerAction.Sleep)]
    public void Queued_wake_cannot_execute_a_different_action_at_the_same_time(PowerAction next)
    {
        var prompt = new ScriptedPrompt();
        var current = original with { Action = next, WakePresetId = null };
        Assert.True(Run(current, Parse(original, Due), prompt: prompt));
        Assert.Empty(prompt.Asked);
        Assert.Empty(power.Calls);
        Assert.Empty(history.Items);
        Assert.Equal(current, Assert.Single(store.Items));
        Assert.Empty(backend.Registered);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void Edited_time_invalidates_an_old_wake_before_the_replacement_is_consumed(bool legacy)
    {
        var prompt = new ScriptedPrompt();
        var current = original with { Action = PowerAction.Shutdown, Time = new(19, 0), WakePresetId = null };
        backend.Register(current, Due.AddHours(11));
        var trigger = legacy ? new ScheduleTrigger(original.Id, Due) : Parse(original, Due);
        Assert.True(Run(current, trigger, prompt: prompt));
        Assert.Empty(prompt.Asked);
        Assert.Empty(power.Calls);
        Assert.Empty(history.Items);
        Assert.Equal(current, Assert.Single(store.Items));
        Assert.Equal(Due.AddHours(11), backend.Registered[current.Id]);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void An_early_wake_never_consumes_a_future_one_shot(bool legacy)
    {
        var trigger = legacy ? new ScheduleTrigger(original.Id, Due) : Parse(original, Due);
        time.Now = Due.AddSeconds(-3);
        Assert.True(Run(original, trigger));
        Assert.True(Assert.Single(store.Items).Enabled);
        Assert.Empty(power.Calls);
        Assert.Empty(history.Items);
        time.Now = Due.AddSeconds(-2);
        Assert.True(Run(original, trigger));
        Assert.False(Assert.Single(store.Items).Enabled);
        Assert.Equal("TurnDisplayOn", Assert.Single(power.Calls));
    }

    [Fact]
    public void Small_clock_skew_does_not_arm_the_same_recurring_occurrence_twice()
    {
        var current = original with { Recurrence = Recurrence.Daily };
        time.Now = Due.AddMilliseconds(-500);
        Assert.True(Run(current, Parse(current, Due)));
        Assert.Equal(Due.AddDays(1), backend.Registered[current.Id]);
        Assert.Single(power.Calls);
    }

    [Fact]
    public void Legacy_injected_dry_runs_remain_available_but_new_stamps_are_always_checked()
    {
        var item = original with { Action = PowerAction.Sleep, Recurrence = Recurrence.Daily, Time = default, WakePresetId = null };
        Assert.True(Run(item, new(item.Id, Due), dry: true));
        Assert.Equal(RunOutcome.DryRun, Assert.Single(history.Items).Outcome);
        Assert.True(Run(item, Parse(original, Due), dry: true));
        Assert.Single(power.Calls);
        Assert.Single(history.Items);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void Postponement_remains_valid_outside_the_original_calendar_including_repeated_checks(bool legacy)
    {
        var item = original with { Action = PowerAction.Shutdown, WakePresetId = null };
        ScheduleTrigger Command(DateTimeOffset instant) => legacy ? new(item.Id, instant) : Parse(item, instant);
        var prompt = new ScriptedPrompt(new PostponeDecision(PostponeChoice.Postpone, TimeSpan.FromMinutes(30)),
            new PostponeDecision(PostponeChoice.Postpone), new PostponeDecision(PostponeChoice.Proceed));
        for (int i = 0; i < 2; i++)
        {
            Assert.True(Run(item, Command(time.Now), prompt: prompt));
            Assert.True(Assert.Single(store.Items).Enabled);
            Assert.Empty(power.Calls);
            time.Now = backend.Registered[item.Id];
        }
        Assert.Equal(Due.AddMinutes(40), time.Now);
        if (!legacy) history.Items.Clear(); // A current stamped postponement does not depend on the history view.
        Assert.True(Run(item, Command(time.Now), prompt: prompt));
        Assert.Equal("Shutdown", Assert.Single(power.Calls));
        Assert.False(Assert.Single(store.Items).Enabled);
    }

    [Fact]
    public void A_stale_postponement_cannot_execute_an_edited_schedule()
    {
        var item = original with { Action = PowerAction.Sleep, WakePresetId = null };
        var current = item with { Time = new(22, 0) };
        time.Now = Due.AddMinutes(10);
        history.Items.Add(new() { ScheduleId = item.Id, Action = item.Action, Outcome = RunOutcome.Postponed,
            RanAt = Due, ScheduledFor = Due });
        Assert.True(Run(current, Parse(item, time.Now)));
        Assert.True(Run(current, new(item.Id, time.Now)));
        Assert.Equal(current, Assert.Single(store.Items));
        Assert.Empty(power.Calls);
    }
}
