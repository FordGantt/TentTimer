#if WINDOWS
using Avalonia.Controls;
using Avalonia.Threading;
using TentTimer.App.Advanced;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    sealed class NoHardware : IPowerController, IWakeVerifier, IIdleTimeProvider
    {
        public int Calls { get; private set; }
        public void Sleep() => Calls++;
        public void Hibernate() => Calls++;
        public void Restart() => Calls++;
        public void Shutdown() => Calls++;
        public void TurnDisplayOn() => Calls++;
        public WakeCheck Check(Guid scheduleId) => WakeCheck.Unknown;
        public TimeSpan IdleTime => TimeSpan.Zero;
    }

    [Theory]
    [InlineData(PowerAction.Shutdown, false, "Timeout", RunOutcome.DryRun)]
    [InlineData(PowerAction.Restart, true, "ProceedButton", RunOutcome.DryRun)]
    [InlineData(PowerAction.Shutdown, true, "CancelTodayButton", RunOutcome.CancelledForToday)]
    [InlineData(PowerAction.Restart, false, "PostponeButton", RunOutcome.Postponed)]
    public Task Scheduled_reminder_consumes_a_duplicate_delivery_and_audits_only_the_final_action(
        PowerAction action, bool active, string answer, RunOutcome outcome) => session.Run(folder =>
    {
        var (services, clock, _, _) = Fixture(folder);
        var archive = new ShutdownArchive(services.DataDirectory);
        archive.SaveOptions(new ShutdownAuditOptions { Detect = true });
        var hardware = new NoHardware();
        var service = services.Schedules;
        var due = clock.GetUtcNow();
        var schedule = new Schedule { Name = "计划测试", Action = action, Time = TimeOnly.FromDateTime(due.LocalDateTime) };
        Assert.Empty(service.Save(schedule));
        var runner = new ScheduledRunner(service, services.Power, hardware, () => true, services.Log,
            hardware, new ScheduledActivityPrompt(() => services), active, TimeSpan.FromMinutes(2),
            new AutomationFeature(() => services), answer == "Timeout" ? 1 : 60);

        int opened = 0;
        bool duplicateHandled = false;
        using var handler = Window.WindowOpenedEvent.AddClassHandler<ActivityDialog>((dialog, _) =>
            Dispatcher.UIThread.Post(() =>
            {
                if (++opened > 1) { dialog.Close(); return; }
                duplicateHandled = runner.Run(schedule.Id, due);
                if (answer == "Timeout") return;
                Click(dialog, Get<Button>(dialog, answer));
                if (answer == "PostponeButton") Click(dialog, Get<Button>(dialog, "ThirtyMinutesButton"));
            }));

        Assert.True(runner.Run(schedule.Id, due));
        Assert.True(duplicateHandled);
        Assert.True(runner.Run(schedule.Id, due));
        Assert.Equal(1, opened);
        var entry = Assert.Single(service.History());
        Assert.Equal(outcome, entry.Outcome);
        if (outcome == RunOutcome.DryRun)
        {
            var audit = Assert.Single(archive.History());
            Assert.Equal(entry.Id, audit.Id);
            Assert.Equal(ShutdownRequest.Simulated, audit.Result);
            Assert.Empty(audit.Snapshot.Applications);
        }
        else Assert.Empty(archive.History());
        Assert.Equal(0, hardware.Calls);
    });

    [Fact]
    public Task Pending_activity_prompt_does_not_override_newer_desktop_edits() => session.Run(folder =>
    {
        var (services, clock, backend, _) = Fixture(folder);
        var hardware = new NoHardware();
        var schedules = services.Schedules;
        services.SaveSettings(services.Settings with { DryRun = false });
        bool DryRun() => services.Settings.DryRun;
        var runner = new ScheduledRunner(schedules,
            new SwitchingPowerController(DryRun, hardware, new DryRunPowerController(services.Log)), hardware, DryRun,
            services.Log, hardware, new ScheduledActivityPrompt(() => services), true, TimeSpan.FromMinutes(2));
        var schedule = new Schedule { Name = "工作结束", Action = PowerAction.Shutdown, Time = new TimeOnly(22, 0) };

        // This drives the same nested STA dispatch frame as --run, but only with a private JSON store
        // and simulated devices. Change state from a second store while the prompt is on screen.
        var desktop = new ScheduleService(new JsonScheduleStore(Path.Combine(services.DataDirectory, "schedules.json")),
            new JsonHistoryStore(Path.Combine(services.DataDirectory, "history.json")), backend, clock, services.Log);
        Action change = () => desktop.Remove(schedule.Id);
        int opened = 0;
        using var handler = Window.WindowOpenedEvent.AddClassHandler<ActivityDialog>((dialog, _) =>
            Dispatcher.UIThread.Post(() =>
            {
                opened++;
                try
                {
                    change();
                    Click(dialog, Get<Button>(dialog, "ProceedButton"));
                }
                finally
                {
                    if (dialog.IsVisible) dialog.Close();
                }
            }));

        void Stale()
        {
            Assert.Empty(schedules.Save(schedule));
            Assert.ThrowsAny<OperationCanceledException>(() => runner.Run(schedule.Id));
            Assert.Empty(schedules.History());
            Assert.Equal(0, hardware.Calls);
        }
        Stale();
        Assert.Null(schedules.Find(schedule.Id));
        change = () => desktop.SetEnabled(schedule.Id, false);
        Stale();
        Assert.False(schedules.Find(schedule.Id)!.Enabled);
        change = () => desktop.Save(schedule with { Recurrence = Recurrence.Weekends });
        Stale();
        Assert.Equal(Recurrence.Weekends.Days, schedules.Find(schedule.Id)!.Recurrence.Days);

        change = () => (services.Settings with { DryRun = true }).Save(Path.Combine(services.DataDirectory, "settings.json"));
        Assert.Empty(schedules.Save(schedule));
        Assert.True(runner.Run(schedule.Id));
        Assert.Equal(4, opened);
        Assert.Equal(RunOutcome.DryRun, Assert.Single(schedules.History()).Outcome);
        Assert.Equal(0, hardware.Calls);
    });
}
#endif
