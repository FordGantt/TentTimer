namespace TentTimer.Core.Tests;

/// <summary>Separate stores and simulated devices sharing only a private data directory.</summary>
public sealed class ScheduleConcurrencyTests : IDisposable
{
    readonly DirectoryInfo folder = Directory.CreateTempSubdirectory("TentTimer-schedule-");
    static readonly DateTimeOffset Due = new(2026, 12, 20, 8, 0, 0, TimeSpan.Zero);
    readonly FixedTime time = new(Due, TimeZoneInfo.Utc);
    string Plans => Path.Combine(folder.FullName, "schedules.json");
    string Log => Path.Combine(folder.FullName, "test.log");

    ScheduleService Open(RecordingBackend? backend = null) => new(
        new JsonScheduleStore(Plans), new JsonHistoryStore(Path.Combine(folder.FullName, "history.json")),
        backend ?? new RecordingBackend(), time, new FileLog(Log));

    ScheduledRunner Start(RecordingPower power, IActivityPrompt? prompt = null, IWakeVerifier? verifier = null,
        RecordingBackend? backend = null) => new(Open(backend), power,
            verifier ?? new FixedWakeVerifier(WakeCheck.WokeOnSchedule), () => true, new FileLog(Log),
            new FakeIdleTime { IdleTime = TimeSpan.Zero }, prompt ?? new ScriptedPrompt(),
            prompt is not null, TimeSpan.FromMinutes(2));

    static Schedule Item(bool once = false) => new()
    {
        Name = "Morning", Time = new(8, 0), Action = PowerAction.Shutdown,
        Recurrence = once ? Recurrence.Once(DateOnly.FromDateTime(Due.Date)) : Recurrence.Daily,
    };

    sealed class RejectingStore : IScheduleStore
    {
        public bool Reject;
        IReadOnlyList<Schedule> saved = [];
        public IReadOnlyList<Schedule> Load() => saved;
        public void Save(IReadOnlyList<Schedule> schedules)
        {
            if (Reject) throw new IOException("Destination is busy");
            saved = schedules;
        }
    }

    [Fact]
    public void Failed_store_swap_compensates_create_reschedule_disable_and_delete()
    {
        var data = new RejectingStore { Reject = true };
        var os = new RecordingBackend();
        var desktop = new ScheduleService(data, new MemoryHistory(), os, time, new ListLog());
        var plan = Item();
        Assert.Throws<IOException>(() => desktop.Save(plan));
        Assert.Empty(os.Registered);
        data.Reject = false;
        Assert.Empty(desktop.Save(plan));
        var original = os.Registered[plan.Id];
        data.Reject = true;
        Assert.Throws<IOException>(() => desktop.Save(plan with { Time = new(12, 40) }));
        Assert.Equal(original, os.Registered[plan.Id]);
        Assert.Throws<IOException>(() => desktop.SetEnabled(plan.Id, false));
        Assert.Equal(original, os.Registered[plan.Id]);
        Assert.Throws<IOException>(() => desktop.Remove(plan.Id));
        Assert.Equal(original, os.Registered[plan.Id]);
        Assert.Equal(plan, Assert.Single(data.Load()));
    }

    [Fact]
    public async Task A_short_external_read_during_replacement_does_not_lose_or_repeat_an_edit()
    {
        var service = Open();
        var plan = Item();
        Assert.Empty(service.Save(plan));
        using var reader = File.Open(Plans, FileMode.Open, FileAccess.Read, FileShare.Read);
        var changed = plan with { Name = "Renamed" };
        var writer = Task.Run(() => service.Save(changed));
        await Task.Delay(60, TestContext.Current.CancellationToken);
        reader.Dispose();
        Assert.Empty(await writer);
        Assert.Equal(changed.Name, Assert.Single(service.All()).Name);
        Assert.Empty(folder.GetFiles("*.tmp"));
    }

    [Fact]
    public async Task Simultaneous_runs_do_not_lose_unrelated_edits_records_or_log_lines()
    {
        var plans = Enumerable.Range(0, 16).Select(_ => Item(true)).ToArray();
        new JsonScheduleStore(Plans).Save(plans);
        var extras = plans.Select(_ => Item()).ToArray();

        await Task.WhenAll(plans.Select((plan, i) => Task.Run(() =>
        {
            var desktop = Open();
            Assert.Empty(desktop.Save(extras[i]));
            var power = new RecordingPower();
            Assert.True(Start(power).Run(plan.Id, Due));
            Assert.Equal("Shutdown", Assert.Single(power.Calls));
            if (i % 2 == 0) desktop.Remove(extras[i].Id);
            else Assert.Empty(desktop.SetEnabled(extras[i].Id, false));
            _ = desktop.Overview(); // concurrent snapshots must always be readable
        })));

        var reopened = Open();
        var ids = plans.Select(p => p.Id);
        Assert.Equal(ids.Order(), reopened.History().Select(r => r.ScheduleId).Order());
        Assert.All(reopened.All(), item => Assert.False(item.Enabled));
        Assert.Equal(ids.Concat(extras.Where((_, i) => i % 2 != 0).Select(p => p.Id)).Order(),
            reopened.All().Select(p => p.Id).Order());
        Assert.Equal(plans.Length, File.ReadLines(Log).Count(line => line.Contains("Running 'Morning'")));
        Assert.Empty(folder.EnumerateFiles("*.tmp", SearchOption.AllDirectories));
    }

    sealed class DuringPrompt(Action change, PostponeChoice choice = PostponeChoice.Proceed) : IActivityPrompt
    {
        public PostponeDecision Ask(Schedule schedule, DateTimeOffset scheduledFor, PowerReminder reminder)
        {
            change();
            return new(choice);
        }
    }

    [Theory]
    [InlineData(true, false)]
    [InlineData(false, false)]
    [InlineData(false, true)]
    public async Task Concurrent_runners_present_one_reminder_and_consume_only_one_occurrence(bool once, bool legacy)
    {
        var item = Item(once);
        new JsonScheduleStore(Plans).Save([item]);
        using var showing = new ManualResetEventSlim();
        using var release = new ManualResetEventSlim();
        int opened = 0;
        var prompt = new DuringPrompt(() =>
        {
            Assert.Equal(1, Interlocked.Increment(ref opened));
            showing.Set();
            Assert.True(release.Wait(TimeSpan.FromSeconds(10)));
        });
        var devices = new[] { new RecordingPower(), new RecordingPower() };
        var first = Task.Run(() => Start(devices[0], prompt).Run(item.Id, legacy ? null : Due));
        try
        {
            Assert.True(showing.Wait(TimeSpan.FromSeconds(10), TestContext.Current.CancellationToken));
            Assert.True(Start(devices[1], prompt).Run(item.Id, legacy ? null : Due));
            Assert.Empty(devices[1].Calls);
        }
        finally { release.Set(); }
        Assert.True(await first);
        Assert.Equal(1, opened);
        Assert.Single(devices.SelectMany(d => d.Calls));
        Assert.Equal(legacy ? null : Due, Assert.Single(Open().History()).ScheduledFor);
        Assert.Equal(!once, Open().Find(item.Id)!.Enabled);
    }

    [Fact]
    public void An_old_countdown_does_not_block_the_next_occurrence_after_rescheduling()
    {
        var plan = Item();
        var moved = plan with { Time = new(8, 1), Action = PowerAction.Restart };
        new JsonScheduleStore(Plans).Save([plan]);
        var oldPower = new RecordingPower();
        var newPower = new RecordingPower();
        var next = new ScriptedPrompt();
        var prompt = new DuringPrompt(() =>
        {
            Assert.Empty(Open().Save(moved));
            time.Now = Due.AddMinutes(1);
            Assert.True(Start(newPower, next).Run(moved.Id, time.Now, ScheduleTrigger.Stamp(moved, time.Now)));
        });
        Assert.True(Start(oldPower, prompt).Run(plan.Id, Due));
        Assert.Empty(oldPower.Calls);
        Assert.Single(next.Asked);
        Assert.Single(newPower.Calls);
        Assert.Equal(PowerAction.Restart, Assert.Single(Open().History()).Action);
    }

    [Theory]
    [InlineData(true, PostponeChoice.Postpone)]
    [InlineData(false, PostponeChoice.Proceed)]
    [InlineData(false, PostponeChoice.CancelledForToday)]
    public void Late_prompt_response_never_restores_a_deleted_or_replaced_schedule(bool remove, PostponeChoice choice)
    {
        var item = Item(true);
        new JsonScheduleStore(Plans).Save([item]);
        var power = new RecordingPower();
        var backend = new RecordingBackend();
        var prompt = new DuringPrompt(() =>
        {
            var desktop = Open(backend);
            if (remove) desktop.Remove(item.Id);
            else Assert.Empty(desktop.Save(item with { Time = new(9, 0) }));
        }, choice);

        Assert.True(Start(power, prompt, backend: backend).Run(item.Id, Due));
        Assert.Empty(power.Calls);
        Assert.Empty(Open().History());
        if (remove) Assert.Null(Open().Find(item.Id));
        else
        {
            Assert.True(Open().Find(item.Id)!.Enabled);
            Assert.Equal(Due.AddHours(1), backend.Registered[item.Id]);
        }
    }

    [Fact]
    public void Clearing_history_and_rearming_preserve_a_postponement_but_cannot_replay_its_original_slot()
    {
        var item = Item(true);
        new JsonScheduleStore(Plans).Save([item]);
        var power = new RecordingPower();
        var prompt = new ScriptedPrompt(new PostponeDecision(PostponeChoice.Postpone));
        Assert.True(Start(power, prompt).Run(item.Id, Due));
        var pending = Assert.Single(Open().Overview(), row => row.Kind == EntryKind.Upcoming);
        Assert.True(pending.IsPostponed);
        Assert.Equal(Due + ScheduledRunner.DefaultPostpone, pending.When);
        Open().ClearPast();
        Assert.Empty(Open().History());
        var afterClear = Assert.Single(Open().Overview());
        Assert.True(afterClear.IsPostponed);
        Assert.Equal(EntryKind.Upcoming, afterClear.Kind);
        Assert.Equal(pending.When, afterClear.When);
        Assert.Empty(afterClear.Outcome);
        var backend = new RecordingBackend();
        Open(backend).ArmAll();
        time.Now = Due + ScheduledRunner.DefaultPostpone;
        Assert.Equal(time.Now, backend.Registered[item.Id]);
        Assert.True(Start(power).Run(item.Id, Due));
        Assert.Empty(power.Calls);
        Assert.Empty(Open().History());
        Assert.True(Start(power).Run(item.Id, time.Now));
        Assert.Single(power.Calls);
        Assert.False(Open().Find(item.Id)!.Enabled);
    }

    [Theory]
    [InlineData("pause")]
    [InlineData("resume")]
    [InlineData("remove")]
    public void A_postponed_one_off_can_be_paused_resumed_or_removed_after_its_original_time(string choice)
    {
        var item = Item(true);
        new JsonScheduleStore(Plans).Save([item]);
        var backend = new RecordingBackend();
        var power = new RecordingPower();
        var prompt = new ScriptedPrompt(new PostponeDecision(PostponeChoice.Postpone));
        Assert.True(Start(power, prompt, backend: backend).Run(item.Id, Due));
        var retry = backend.Registered[item.Id];
        time.Now = Due.AddMinutes(1);
        if (choice == "remove") Open(backend).Remove(item.Id);
        else Assert.Empty(Open(backend).SetEnabled(item.Id, false));
        Open(backend).ClearPast();
        Open(backend).ArmAll();
        Assert.Empty(backend.Registered);
        if (choice == "remove") Assert.Empty(Open().Overview());
        else
        {
            var paused = Assert.Single(Open().Overview());
            Assert.Equal(EntryKind.Paused, paused.Kind);
            Assert.Equal(retry, paused.When);
            Assert.False(paused.Schedule!.Enabled);
            if (choice == "resume")
            {
                Assert.Empty(Open(backend).SetEnabled(item.Id, true));
                Assert.Equal(retry, backend.Registered[item.Id]);
            }
        }
        time.Now = retry;
        Assert.Equal(choice == "resume", Start(power).Run(item.Id, retry, ScheduleTrigger.Stamp(item, retry)));
        Assert.Equal(choice == "resume" ? 1 : 0, power.Calls.Count);
    }

    [Fact]
    public void Pending_retries_sort_by_actual_time_without_affecting_draft_previews_or_future_edits()
    {
        var original = Item();
        var other = Item() with { Time = new(8, 5) };
        new JsonScheduleStore(Plans).Save([original, other]);
        var service = Open();
        service.Postpone(original, Due.AddMinutes(10));
        var rows = Open().Overview();
        Assert.Equal([other.Id, original.Id], rows.Select(row => row.Schedule!.Id));
        Assert.Equal(Due.AddMinutes(10), rows[1].When);
        Assert.Equal(original.Time, rows[1].Schedule!.Time);
        Assert.Equal(Due.AddDays(1), service.NextRun(original));
        var edited = original with { Time = new(9, 0) };
        Assert.Equal(Due.AddHours(1), service.NextRun(edited));
        Assert.Empty(service.Save(edited));
        var updated = Open().Overview().Last();
        Assert.False(updated.IsPostponed);
        Assert.Equal(Due.AddHours(1), updated.When);
    }

    sealed class DuringWake(Action check) : IWakeVerifier
    {
        public WakeCheck Check(Guid scheduleId)
        {
            check();
            return WakeCheck.WokeOnSchedule;
        }
    }

    [Fact]
    public void A_wake_is_claimed_before_slow_confirmation_and_released_for_a_new_day_or_explicit_recreation()
    {
        var item = Item() with { Action = PowerAction.Wake };
        Assert.Empty(Open().Save(item));
        var power = new RecordingPower();
        var verifier = new DuringWake(() =>
        {
            Assert.Empty(Open().History());
            Assert.True(Start(power).Run(item.Id, Due));
        });
        Assert.True(Start(power, verifier: verifier).Run(item.Id, Due));
        Assert.Single(power.Calls);
        Assert.Single(Open().History());
        Open().ClearPast();
        Assert.True(Start(power).Run(item.Id, Due));
        Assert.Single(power.Calls);
        time.Now = Due.AddDays(1);
        Assert.True(Start(power).Run(item.Id, time.Now));
        Assert.Equal(2, power.Calls.Count);
        Open().Remove(item.Id);
        Assert.Empty(Open().Save(item));
        Assert.True(Start(power).Run(item.Id, time.Now));
        Assert.Equal(3, power.Calls.Count);
    }

    [Fact]
    public void Stale_cleanup_cannot_remove_a_rescheduled_plan_or_restore_a_deleted_run()
    {
        var item = Item(true);
        new JsonScheduleStore(Plans).Save([item]);
        var old = Assert.Single(Open().Overview());
        Assert.Empty(Open().Save(item with { Time = new(9, 0) }));
        Open().RemovePast(old);
        Assert.Equal(new TimeOnly(9, 0), Open().Find(item.Id)!.Time);

        var record = new RunRecord { ScheduleId = item.Id, RanAt = Due };
        Open().Record(record);
        Open().ClearPast();
        Open().Record(record with { Outcome = RunOutcome.Failed }, replaceOnly: true);
        Assert.Empty(Open().History());
        Assert.True(Open().Find(item.Id)!.Enabled);
    }

    public void Dispose() => folder.Delete(recursive: true);
}
