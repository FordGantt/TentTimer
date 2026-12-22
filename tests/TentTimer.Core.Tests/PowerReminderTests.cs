namespace TentTimer.Core.Tests;

public sealed class PowerReminderTests
{
    static readonly DateTimeOffset Due = new(2026, 12, 21, 7, 40, 0, TimeSpan.Zero);

    [Theory]
    [InlineData(PowerAction.Shutdown, true, true, 95, 95, true)]
    [InlineData(PowerAction.Restart, true, false, 95, 95, false)]
    [InlineData(PowerAction.Shutdown, false, true, 95, 95, false)]
    [InlineData(PowerAction.Restart, false, false, 0, 0, false)]
    [InlineData(PowerAction.Shutdown, true, true, 0, 120, true)]
    [InlineData(PowerAction.Restart, true, false, 900, 600, false)]
    [InlineData(PowerAction.Sleep, true, true, 95, 120, true)]
    [InlineData(PowerAction.Sleep, true, false, 95, 0, false)]
    [InlineData(PowerAction.Wake, true, true, 95, 0, false)]
    public void A_single_reminder_owns_the_countdown_and_the_action(PowerAction action, bool checkActivity,
        bool active, int seconds, int expectedSeconds, bool defer)
    {
        var plan = new Schedule { Action = action, Name = "Only once", Time = new(7, 40) };
        var store = new MemoryStore();
        store.Save([plan]);
        var power = new RecordingPower();
        var prompt = new ScriptedPrompt();
        var log = new ListLog();
        var schedules = new ScheduleService(store, new MemoryHistory(), new RecordingBackend(),
            new FixedTime(Due, TimeZoneInfo.Utc), log);
        var runner = new ScheduledRunner(schedules, power, new FixedWakeVerifier(WakeCheck.WokeOnSchedule),
            () => true, log, new FakeIdleTime { IdleTime = active ? TimeSpan.Zero : TimeSpan.FromHours(1) },
            prompt, checkActivity, TimeSpan.FromMinutes(2), reminderSeconds: seconds);
        Assert.True(runner.Run(plan.Id, Due));
        Assert.True(runner.Run(plan.Id, Due));
        Assert.Single(power.Calls);
        Assert.Equal(RunOutcome.DryRun, Assert.Single(schedules.History()).Outcome);
        if (expectedSeconds == 0)
        {
            Assert.Empty(prompt.Asked);
            return;
        }
        Assert.Equal(plan, Assert.Single(prompt.Asked));
        var timing = Assert.Single(prompt.Reminders);
        Assert.Equal(TimeSpan.FromSeconds(expectedSeconds), timing.Duration);
        Assert.Equal(defer ? PostponeChoice.Postpone : PostponeChoice.Proceed, timing.OnTimeout(false).Choice);
        Assert.Equal(ScheduledRunner.DefaultPostpone, timing.OnTimeout(true).PostponeBy);
    }

    [Theory]
    [InlineData(600, RunOutcome.DryRun)]
    [InlineData(7200, RunOutcome.SkippedLate)]
    public void Allow_the_requested_countdown_but_never_execute_a_stale_callback(int elapsed, RunOutcome expected)
    {
        var time = new FixedTime(Due, TimeZoneInfo.Utc);
        var plan = new Schedule { Action = PowerAction.Restart, Time = new(7, 40), Name = "Countdown" };
        var store = new MemoryStore();
        store.Save([plan]);
        var calls = new RecordingPower();
        var log = new ListLog();
        var schedules = new ScheduleService(store, new MemoryHistory(), new RecordingBackend(), time, log);
        var runner = new ScheduledRunner(schedules, calls, new FixedWakeVerifier(WakeCheck.Unknown), () => true,
            log, new FakeIdleTime(), new ElapsedPrompt(time, elapsed), false, TimeSpan.Zero, reminderSeconds: 600);
        Assert.True(runner.Run(plan.Id, Due));
        Assert.Equal(expected, Assert.Single(schedules.History()).Outcome);
        Assert.Equal(expected == RunOutcome.DryRun ? 1 : 0, calls.Calls.Count);
    }

    sealed class ElapsedPrompt(FixedTime time, int seconds) : IActivityPrompt
    {
        public PostponeDecision Ask(Schedule schedule, DateTimeOffset scheduledFor, PowerReminder reminder)
        {
            time.Now = time.Now.AddSeconds(seconds);
            return reminder.OnTimeout(false);
        }
    }

    [Fact]
    public void Legacy_settings_preserve_preferences_and_discard_obsolete_fields_on_normal_save()
    {
        var root = Directory.CreateTempSubdirectory("TentTimer-legacy-");
        try
        {
            var path = Path.Combine(root.FullName, "settings.json");
            const string previous = """
                {"DryRun":true,"Theme":"Dark","Language":"zh-Hans","UseModernStandby":true,
                 "PauseForActiveUse":true,"IdleThresholdSeconds":81,"ShutdownGraceSeconds":143,
                 "ParentalModeEnabled":true,"ParentalModePasswordHash":"old","AppPassword":{"FailedAttempts":3}}
                """;
            File.WriteAllText(path, previous);
            var settings = AppSettings.Load(path);
            Assert.Equal(previous, File.ReadAllText(path));
            Assert.True(settings.DryRun && settings.UseModernStandby && settings.PauseForActiveUse);
            Assert.Equal(81, settings.IdleThresholdSeconds);
            Assert.Equal(143, settings.ReminderSeconds);
            Assert.Equal("Dark", settings.Theme);
            Assert.Equal("zh-Hans", settings.Language);
            settings.Save(path);
            var saved = File.ReadAllText(path);
            Assert.DoesNotContain("Password", saved);
            Assert.DoesNotContain("Parental", saved);
            Assert.DoesNotContain("ShutdownGraceSeconds", saved);
            Assert.Contains("ReminderSeconds", saved);
            Assert.Equal(settings, AppSettings.Load(path));
        }
        finally { root.Delete(true); }
    }
}
