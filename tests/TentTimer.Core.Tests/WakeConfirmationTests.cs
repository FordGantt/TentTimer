using TentTimer.Core;

namespace TentTimer.Core.Tests;

public sealed class WakeConfirmationTests
{
    static readonly DateTimeOffset Due = new(2026, 12, 20, 8, 0, 0, TimeSpan.Zero);
    readonly MemoryStore store = new();
    readonly MemoryHistory history = new();
    readonly RecordingPower power = new();
    readonly RecordingBackend backend = new();
    readonly FixedTime clock = new(Due, TimeZoneInfo.Utc);
    readonly ListLog log = new();
    readonly Probe probe = new();
    readonly Effects effects = new();
    readonly Schedule schedule = new()
    {
        Name = "Daylight", Action = PowerAction.Wake, WakePresetId = Guid.NewGuid(),
        Time = new(8, 0), Recurrence = Recurrence.Once(new(2026, 12, 20))
    };

    sealed class Probe : IWakeVerifier
    {
        public readonly List<(Guid Id, DateTimeOffset? Due)> Calls = [];
        public readonly Queue<WakeCheck> Results = new();
        public WakeCheck Check(Guid id) => throw new InvalidOperationException("Missing occurrence");
        public WakeCheck Check(Guid id, DateTimeOffset? due)
        {
            Calls.Add((id, due));
            return Results.Count == 0 ? WakeCheck.Unknown : Results.Dequeue();
        }
    }

    sealed class Effects : IScheduleEffects
    {
        public int Confirmations;
        public bool Enabled = true;
        public bool Throw;
        public WakeCheck? Final;
        public Action<bool>? BeforePower(Schedule schedule, RunRecord record) => null;
        public WakeCheck ConfirmWake(Schedule schedule, RunRecord record, WakeCheck initial, Func<WakeCheck> recheck)
        {
            Confirmations++;
            if (Throw) throw new IOException("simulated profile read failure");
            if (!Enabled) return initial;
            for (int i = 0; i < 3 && initial != WakeCheck.WokeOnSchedule; ++i) initial = recheck();
            return initial;
        }
        public void AfterWake(Schedule schedule, RunRecord record, WakeCheck check) => Final = check;
    }

    ScheduledRunner Runner(Schedule item, bool dryRun = false)
    {
        store.Items.Add(item);
        var schedules = new ScheduleService(store, history, backend, clock, log);
        return new(schedules, power, probe, () => dryRun, log, new FakeIdleTime(), new ScriptedPrompt(),
            true, TimeSpan.FromMinutes(1), effects);
    }

    [Fact]
    public void Late_event_changes_both_history_and_the_preset_decision_once()
    {
        probe.Results.Enqueue(WakeCheck.AlreadyAwake);
        probe.Results.Enqueue(WakeCheck.Unknown);
        probe.Results.Enqueue(WakeCheck.WokeOnSchedule);
        Assert.True(Runner(schedule).Run(schedule.Id, Due));
        Assert.Equal(3, probe.Calls.Count);
        Assert.All(probe.Calls, call => { Assert.Equal(schedule.Id, call.Id); Assert.Equal(Due, call.Due); });
        Assert.Equal(1, effects.Confirmations);
        Assert.Equal(WakeCheck.WokeOnSchedule, effects.Final);
        Assert.Equal("Woke the computer on schedule", Assert.Single(history.Items).Detail);
        Assert.Equal("TurnDisplayOn", Assert.Single(power.Calls));
        Assert.False(Assert.Single(store.Items).Enabled);
    }

    [Fact]
    public void Without_confirmation_both_consumers_receive_the_last_result()
    {
        Assert.True(Runner(schedule).Run(schedule.Id, Due));
        Assert.Equal(4, probe.Calls.Count);
        Assert.Equal(WakeCheck.Unknown, effects.Final);
        Assert.Equal(RunOutcome.WakeUnconfirmed, Assert.Single(history.Items).Outcome);
        Assert.Equal("Could not confirm what woke the computer", Assert.Single(history.Items).Detail);
    }

    [Fact]
    public void A_late_resume_inside_the_callback_window_neither_replays_nor_claims_a_wake()
    {
        clock.Now = Due.AddSeconds(214);
        probe.Results.Enqueue(WakeCheck.ResumedLate);
        Assert.True(Runner(schedule).Run(schedule.Id, Due));
        var record = Assert.Single(history.Items);
        Assert.Equal(Due, record.ScheduledFor);
        Assert.Equal(RunOutcome.SkippedLate, record.Outcome);
        Assert.Equal(nameof(WakeCheck.ResumedLate), record.Detail);
        Assert.False(Assert.Single(store.Items).Enabled);
        Assert.Empty(power.Calls);
        Assert.Single(probe.Calls);
        Assert.Equal(0, effects.Confirmations);
        Assert.Null(effects.Final);
    }

    [Fact]
    public void Existing_history_is_corrected_once_only_with_a_matching_recent_sleep_interval()
    {
        var service = new ScheduleService(store, history, backend, clock, log);
        var sleep = new SleepInterval(Due.AddMinutes(-6), Due.AddSeconds(214));
        var row = new RunRecord { Action = PowerAction.Wake, ScheduledFor = Due, RanAt = Due.AddSeconds(216),
            Detail = "The computer was already awake", Outcome = RunOutcome.Done, ScheduleId = schedule.Id };
        RunRecord[] other = [
            row with { Id = Guid.NewGuid(), Action = PowerAction.Shutdown },
            row with { Id = Guid.NewGuid(), ScheduledFor = Due.AddSeconds(200) },
            row with { Id = Guid.NewGuid(), RanAt = Due.AddSeconds(2) },
            row with { Id = Guid.NewGuid(), Outcome = RunOutcome.DryRun },
            row with { Id = Guid.NewGuid(), Detail = "Woke the computer on schedule" }
        ];
        history.Items.AddRange([row, ..other]);
        store.Items.Add(schedule);
        Assert.Equal(0, service.CorrectLateWakeHistory(sleep));
        clock.Now = sleep.Resumed.AddDays(1);
        Assert.Equal(0, service.CorrectLateWakeHistory(sleep));
        clock.Now = Due.AddHours(1);
        Assert.Equal(0, service.CorrectLateWakeHistory(sleep with { Entered = Due.AddSeconds(1) }));
        Assert.Equal(0, service.CorrectLateWakeHistory(sleep with { Resumed = Due.AddSeconds(60) }));
        Assert.Equal(1, service.CorrectLateWakeHistory(sleep));
        Assert.Equal(0, service.CorrectLateWakeHistory(sleep));
        Assert.Equal(row with { Outcome = RunOutcome.SkippedLate, Detail = nameof(WakeCheck.ResumedLate),
            InitialWakeDetail = row.Detail }, history.Items[0]);
        Assert.Equal(other, history.Items.Skip(1));
        Assert.Equal(schedule, Assert.Single(store.Items));
        Assert.Empty(backend.Registered);
        history.Items.Clear();
        Assert.Equal(0, service.CorrectLateWakeHistory(sleep));
        Assert.Empty(history.Items);
    }

    [Theory]
    [InlineData(true, true, true, WakeCheck.Unknown)]
    [InlineData(false, false, true, WakeCheck.Unknown)]
    [InlineData(false, true, false, WakeCheck.Unknown)]
    [InlineData(false, true, true, WakeCheck.WokeOnSchedule)]
    public void Disabled_simulated_unbound_or_confirmed_wakes_get_only_one_read(
        bool simulation, bool linked, bool enabled, WakeCheck initial)
    {
        effects.Enabled = enabled;
        probe.Results.Enqueue(initial);
        var item = linked ? schedule : schedule with { WakePresetId = null };
        Assert.True(Runner(item, simulation).Run(item.Id, Due));
        Assert.Single(probe.Calls);
        Assert.Equal(enabled ? 0 : 1, effects.Confirmations);
        if (linked) Assert.Equal(initial, effects.Final);
        else Assert.Null(effects.Final);
    }

    [Fact]
    public void A_failed_confirmation_keeps_the_original_observation_and_the_wake_succeeds()
    {
        effects.Throw = true;
        probe.Results.Enqueue(WakeCheck.OtherWakeSource);
        Assert.True(Runner(schedule).Run(schedule.Id, Due));
        Assert.Equal(WakeCheck.OtherWakeSource, effects.Final);
        var logged = Assert.Single(history.Items);
        Assert.Equal(RunOutcome.Done, logged.Outcome);
        Assert.Equal("Something else woke the computer", logged.Detail);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void An_old_trigger_cannot_disable_a_rescheduled_one_shot(bool linked)
    {
        var edited = schedule with { Time = new(8, 45), WakePresetId = linked ? schedule.WakePresetId : null };
        backend.Register(edited, Due.AddMinutes(45));
        Assert.True(Runner(edited).Run(edited.Id, Due));
        Assert.Equal(edited, Assert.Single(store.Items));
        Assert.Equal(Due.AddMinutes(45), backend.Registered[edited.Id]);
        Assert.Empty(history.Items);
        Assert.Empty(power.Calls);
        Assert.Empty(probe.Calls);
        Assert.Null(effects.Final);
    }

    [Fact]
    public void One_time_wake_comparison_uses_the_schedule_zone_and_instant_not_local_clock_fields()
    {
        var zone = TimeZoneInfo.CreateCustomTimeZone("Example zone", TimeSpan.FromHours(8), "Example", "Example");
        var service = new ScheduleService(store, history, backend, new FixedTime(Due, zone), log);
        var instant = Due.AddHours(-8);
        Assert.True(service.MatchesWakeOccurrence(schedule, instant));
        Assert.True(service.MatchesWakeOccurrence(schedule, instant.ToOffset(TimeSpan.FromHours(2))));
        Assert.False(service.MatchesWakeOccurrence(schedule, instant.AddDays(-1)));
        Assert.True(service.MatchesWakeOccurrence(schedule with { Action = PowerAction.Shutdown }, instant.AddMinutes(30)));
    }

    [Fact]
    public void Legacy_wake_without_at_still_runs_without_automatic_rechecks()
    {
        Assert.True(Runner(schedule).Run(schedule.Id));
        Assert.Null(Assert.Single(probe.Calls).Due);
        Assert.Equal(0, effects.Confirmations);
        Assert.Equal("TurnDisplayOn", Assert.Single(power.Calls));
        Assert.False(Assert.Single(store.Items).Enabled);
    }
}
