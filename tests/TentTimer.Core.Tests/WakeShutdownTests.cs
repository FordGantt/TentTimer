namespace TentTimer.Core.Tests;

public sealed class WakeShutdownTests
{
    static readonly DateTimeOffset Now = new(2026, 12, 22, 5, 0, 0, TimeSpan.Zero); // Tuesday
    readonly MemoryStore store = new();
    readonly ScheduleService service;
    readonly Schedule wake = new() { Name = "Start", Action = PowerAction.Wake, Time = new(7, 0) };
    readonly Schedule end = new() { Name = "Stop", Action = PowerAction.Shutdown, Time = new(7, 40) };

    public WakeShutdownTests()
    {
        service = new(store, new MemoryHistory(), new RecordingBackend(), new FixedTime(Now, TimeZoneInfo.Utc), new ListLog());
        store.Items.Add(wake);
    }

    [Fact]
    public void The_previous_enabled_action_matters_even_if_rows_are_reordered_or_the_editor_is_reopened()
    {
        Assert.True(service.FollowsWake(end));
        Assert.True(service.FollowsWake(end with { Enabled = false }));
        Assert.True(service.FollowsWake(end with { Action = PowerAction.Restart }));
        Assert.False(service.FollowsWake(end with { Action = PowerAction.Sleep }));
        Assert.False(service.FollowsWake(end with { Action = PowerAction.Wake }));
        Assert.False(service.FollowsWake(end with { Time = wake.Time }));
        store.Items.Insert(0, end with { LockedRetryFor = PowerAction.Shutdown });
        Assert.True(service.FollowsWake(end));
        var middle = new Schedule { Name = "Pause", Action = PowerAction.Sleep, Time = new(7, 12) };
        store.Items.Add(middle);
        Assert.False(service.FollowsWake(end));
        store.Items[2] = middle with { Enabled = false };
        Assert.True(service.FollowsWake(end));
        store.Items[1] = wake with { Enabled = false };
        Assert.False(service.FollowsWake(end));
    }

    [Fact]
    public void One_off_weekly_and_overnight_pairs_follow_the_calendar_not_a_clock_string()
    {
        var tuesday = new DateOnly(2026, 12, 22);
        var first = wake with { Time = new(23, 50), Recurrence = Recurrence.Once(tuesday) };
        store.Items[0] = first;
        var second = end with { Time = new(0, 15), Recurrence = Recurrence.Once(tuesday.AddDays(1)) };
        Assert.True(service.FollowsWake(second));
        Assert.False(service.FollowsWake(second with { Recurrence = Recurrence.Once(tuesday.AddDays(2)) }));
        Assert.True(service.FollowsWake(second with { Recurrence = Recurrence.Weekly(DayOfWeek.Wednesday) }));
        Assert.False(service.FollowsWake(second with { Recurrence = Recurrence.Weekly(DayOfWeek.Friday) }));
        store.Items[0] = first with { Recurrence = Recurrence.Weekly(DayOfWeek.Tuesday) };
        Assert.True(service.FollowsWake(second));
        Assert.True(service.FollowsWake(second with { Recurrence = Recurrence.Weekly(DayOfWeek.Wednesday) }));
        Assert.False(service.FollowsWake(second with { Recurrence = Recurrence.Weekly(DayOfWeek.Thursday) }));
        store.Items.Add(new() { Action = PowerAction.Restart, Time = new(0, 2), Recurrence = second.Recurrence });
        Assert.False(service.FollowsWake(second));
        // The one-off interrupts tomorrow, but future weekly occurrences still need a decision.
        Assert.True(service.FollowsWake(second with { Recurrence = Recurrence.Weekly(DayOfWeek.Wednesday) }));
    }

    [Fact]
    public void Changing_consent_does_not_lose_a_snooze_or_reset_a_consumed_slot()
    {
        var due = Now.AddMinutes(160);
        var delayed = due.AddMinutes(10);
        var clock = new FixedTime(Now, TimeZoneInfo.Utc);
        var os = new RecordingBackend();
        var actions = new ScheduleService(store, new MemoryHistory(), os, clock, new ListLog());
        Assert.Empty(actions.Save(end));
        clock.Now = due;
        actions.Postpone(end, delayed, due);
        Assert.True(actions.Consumed(end, due));
        var approved = end with { LockedRetryFor = end.Action };
        Assert.Empty(actions.Save(approved));
        Assert.Equal(delayed, os.Registered[end.Id]);
        Assert.True(actions.Consumed(approved, due));
        Assert.Empty(actions.Save(end));
        Assert.Equal(delayed, os.Registered[end.Id]);
        Assert.True(actions.Consumed(end, due));
        Assert.False((approved with { Action = PowerAction.Restart }).AllowsLockedRetry);
    }

    [Fact]
    public void An_existing_stamped_calendar_cannot_gain_or_retain_consent_by_accident()
    {
        var original = end with { Id = new Guid("00000000-0000-4000-8000-000000000123") };
        var at = DateTimeOffset.FromUnixTimeSeconds(1797896400);
        var prior = ScheduleTrigger.Arguments(original, at, weekly: true);
        Assert.Contains("697FCCA25E03398AC85D5540920702CD752C2CBF7C9500B5F175158F5E695B95", prior);
        Assert.True(ScheduleTrigger.TryParse(prior.Split(' '), out var old));
        var approved = original with { LockedRetryFor = PowerAction.Shutdown };
        Assert.True(old.Matches(original));
        Assert.False(old.Matches(approved));
        Assert.True(ScheduleTrigger.TryParse(ScheduleTrigger.Arguments(approved, at, true).Split(' '), out var updated));
        Assert.True(updated.Matches(approved));
        Assert.False(updated.Matches(original));
    }
}
