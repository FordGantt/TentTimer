using Avalonia;
using TentTimer.App.ViewModels;
using TentTimer.Core;

namespace TentTimer.App.Tests;

/// <summary>Runs on the existing headless UI thread. The only scheduler and power device are in memory.</summary>
internal static class ScheduleWorkflow
{
    public static void Verify(string directory)
    {
        var app = Application.Current!;
        var originalTheme = app.RequestedThemeVariant;
        var originalLanguage = UiText.Current.Code;
        var folder = Directory.CreateDirectory(Path.Combine(directory, $"workflow-{Guid.NewGuid():N}")).FullName;
        var settingsFile = Path.Combine(folder, "settings.json");
        var settings = new AppSettings
        {
            Language = "en", DryRun = true, CheckForUpdates = false, StartAtSignInDefaultApplied = true,
        };
        settings.Save(settingsFile);
        var platform = new FakePlatform();
        var schedules = new ScheduleService(
            new JsonScheduleStore(Path.Combine(folder, "schedules.json")),
            new JsonHistoryStore(Path.Combine(folder, "history.json")), platform, TimeProvider.System, platform);
        var services = new AppServices
        {
#if WINDOWS
            AutomationAuthority = new MemoryAuthority(),
#endif
            DataDirectory = folder, Settings = settings, Capabilities = new(true, false, true, false, false, true),
            LoginItem = null, Log = platform, Power = platform, Schedules = schedules,
            SleepRequests = new SleepRequestMarker(Path.Combine(folder, "sleep.txt"), TimeProvider.System),
            Runner = null!, // No runner, startup hooks, OS scheduler, or updater checks.
        };

        try
        {
            UiText.SetLanguage(settings.Language);
            using var vm = new MainViewModel(services, new Updater(platform));
            var id = VerifyEditor(vm, schedules, platform, settingsFile);
            VerifyToggle(vm, schedules, platform, id);
            VerifyHistory(vm, schedules, platform, id);
            VerifyDelete(vm, schedules, platform, id);
            Assert.Equal(0, platform.PowerCalls);
            Assert.False(AppSettings.Load(settingsFile).CheckForUpdates);
        }
        finally
        {
            UiText.SetLanguage(originalLanguage);
            app.RequestedThemeVariant = originalTheme;
        }
    }

    static Guid VerifyEditor(MainViewModel vm, ScheduleService schedules, FakePlatform platform, string settingsFile)
    {
        vm.NewScheduleCommand.Execute(null);
        Assert.True(vm.IsEditorOpen);
        vm.Time = null;
        RejectSave();
        vm.AtCommand.Execute("23:30");
        vm.IsOnce = true;
        vm.Date = null;
        RejectSave();
        vm.Date = DateTime.Today.AddDays(-2);
        RejectSave();
        vm.IsOnce = false;
        vm.PickDaysCommand.Execute("none");
        RejectSave();

        vm.PickDaysCommand.Execute("weekdays");
        vm.Name = "  Night · 晚安  ";
        vm.SelectedAction = vm.Actions.Single(a => a.Action == PowerAction.Shutdown);
        vm.SaveCommand.Execute(null);
        Assert.False(vm.IsEditorOpen);
        var created = Assert.Single(schedules.All());
        Assert.Equal("Night · 晚安", created.Name);
        Assert.Equal(PowerAction.Shutdown, created.Action);
        Assert.Equal(new TimeOnly(23, 30), created.Time);
        Assert.Equal(Recurrence.Weekdays.Days, created.Recurrence.Days);
        Assert.Equal(schedules.NextRun(created), platform.Armed[created.Id]);

        int calls = platform.Calls;
        vm.EditCommand.Execute(Assert.Single(vm.Rows));
        Assert.True(vm.IsEditorOpen);
        vm.Name = "Uncommitted";
        vm.AtCommand.Execute("22:15");
        vm.PickDaysCommand.Execute("weekends");
        var days = vm.Days.Select(d => d.IsSelected).ToArray();
        vm.SelectedLanguage = UiText.Preference("zh-Hans");
        vm.SelectedTheme = ThemeChoice.Dark;
        Assert.Equal("zh-Hans", AppSettings.Load(settingsFile).Language);
        vm.SelectedTheme = ThemeChoice.Light;
        vm.SelectedTheme = ThemeChoice.System;
        vm.SelectedLanguage = UiText.Preference("en");
        Assert.Equal(created.Id, vm.EditingId);
        Assert.Equal("Uncommitted", vm.Name);
        Assert.Equal(new TimeSpan(22, 15, 0), vm.Time);
        Assert.Equal(days, vm.Days.Select(d => d.IsSelected));
        vm.CancelEditCommand.Execute(null);
        Assert.True(vm.Dialog?.IsDiscardEditor);
        vm.ConfirmCommand.Execute(null);
        Assert.False(vm.IsEditorOpen);
        Assert.Equal(created.Name, Assert.Single(schedules.All()).Name);
        vm.SettingDryRun = false;
        Assert.False(AppSettings.Load(settingsFile).DryRun);
        vm.SettingDryRun = true;
        Assert.True(AppSettings.Load(settingsFile).DryRun);
        Assert.Equal(calls, platform.Calls);

        vm.EditCommand.Execute(Assert.Single(vm.Rows));
        Assert.Equal(created.Name, vm.Name);
        vm.AtCommand.Execute("22:15");
        vm.PickDaysCommand.Execute("weekends");
        vm.SelectedAction = vm.Actions.Single(a => a.Action == PowerAction.Sleep);
        vm.SaveCommand.Execute(null);
        var edited = Assert.Single(schedules.All());
        Assert.Equal(created.Id, edited.Id);
        Assert.Equal(PowerAction.Sleep, edited.Action);
        Assert.Equal(new TimeOnly(22, 15), edited.Time);
        Assert.Equal(Recurrence.Weekends.Days, edited.Recurrence.Days);
        Assert.Equal(schedules.NextRun(edited), platform.Armed[edited.Id]);
        return created.Id;

        void RejectSave()
        {
            vm.SaveCommand.Execute(null);
            Assert.True(vm.IsEditorOpen && vm.HasError);
            Assert.Empty(schedules.All());
            Assert.Equal(0, platform.Calls);
        }
    }

    static void VerifyToggle(MainViewModel vm, ScheduleService schedules, FakePlatform platform, Guid id)
    {
        Toggle();
        Assert.True(Assert.Single(vm.Rows).IsPaused);
        Assert.False(schedules.Find(id)!.Enabled);
        Assert.Empty(platform.Armed);

        var calls = platform.Calls;
        platform.RejectRegistration = true;
        Toggle();
        Assert.Equal(calls + 1, platform.Calls);
        Assert.True(vm.HasError || vm.HasNotice);
        Assert.True(Assert.Single(vm.Rows).IsPaused);
        Assert.False(schedules.Find(id)!.Enabled);
        Assert.Empty(platform.Armed);
        platform.RejectRegistration = false;
        Toggle();
        Assert.True(Assert.Single(vm.Rows).IsUpcoming);
        Assert.True(schedules.Find(id)!.Enabled);
        Assert.Contains(id, platform.Armed.Keys);

        void Toggle() => vm.ToggleCommand.Execute(Assert.Single(vm.Rows));
    }

    static void VerifyHistory(MainViewModel vm, ScheduleService schedules, FakePlatform platform, Guid id)
    {
        vm.NewScheduleCommand.Execute(null);
        vm.SelectedAction = vm.Actions.Single(a => a.Action == PowerAction.Restart);
        vm.Name = "";
        vm.IsOnce = true;
        var date = DateTime.Today.AddDays(3);
        vm.Date = date;
        vm.AtCommand.Execute("12:00");
        vm.SaveCommand.Execute(null);
        var once = Assert.Single(schedules.All(), s => s.Id != id);
        Assert.True(once.UseActionName);
        Assert.Equal(DateOnly.FromDateTime(date), once.Recurrence.Date);
        Assert.Equal(PowerAction.Restart, once.Action);

        schedules.Record(new RunRecord
        {
            ScheduleId = id, Name = "Night · 晚安", Action = PowerAction.Sleep,
            Outcome = RunOutcome.DryRun, RanAt = DateTimeOffset.Now.AddHours(-2),
        });
        var calls = platform.Calls;
        vm.SelectedFilter = vm.Filters.Single(f => f.Key == "Upcoming");
        vm.SelectedActionFilter = vm.ActionFilters.Single(f => f.Action == PowerAction.Restart);
        Assert.Equal(once.Id, Assert.Single(vm.Rows).Entry.Schedule?.Id);
        vm.SearchText = "  NIGHT  ";
        Assert.Empty(vm.Rows);
        vm.SelectedActionFilter = vm.ActionFilters.Single(f => f.Action == PowerAction.Sleep);
        Assert.Equal(id, Assert.Single(vm.Rows).Entry.Schedule?.Id);
        vm.SelectedFilter = vm.Filters.Single(f => f.Key == "Past");
        vm.SearchText = "晚安";
        var past = Assert.Single(vm.Rows);
        Assert.True(past.IsPast);
        Assert.False(past.CanToggle);
        Assert.Equal(RunOutcome.DryRun, past.Entry.Run?.Outcome);
        vm.SearchText = "";
        vm.SelectedActionFilter = vm.ActionFilters.Single(f => f.Action is null);

        vm.ClearPastCommand.Execute(null);
        Assert.True(vm.IsDialogOpen);
        vm.CloseDialogCommand.Execute(null);
        Assert.False(vm.IsDialogOpen);
        Assert.Single(schedules.History());
        vm.ClearPastCommand.Execute(null);
        Assert.True(vm.IsDialogOpen);
        Assert.Single(schedules.History());
        vm.ConfirmCommand.Execute(null);
        Assert.False(vm.IsDialogOpen);
        Assert.Empty(schedules.History());
        Assert.Empty(vm.Rows);
        vm.SelectedFilter = vm.Filters.Single(f => f.Key == "All");
        Assert.Contains(vm.Rows, r => r.Entry.Schedule?.Id == id);
        Assert.Contains(vm.Rows, r => r.Entry.Schedule?.Id == once.Id);
        Assert.Equal(calls, platform.Calls);
    }

    static void VerifyDelete(MainViewModel vm, ScheduleService schedules, FakePlatform platform, Guid id)
    {
        var calls = platform.Calls;
        AskToDelete();
        vm.CloseDialogCommand.Execute(null);
        Assert.False(vm.IsDialogOpen);
        Assert.Equal(calls, platform.Calls);

        AskToDelete();
        vm.ConfirmCommand.Execute(null);
        Assert.False(vm.IsDialogOpen);
        Assert.Null(schedules.Find(id));
        Assert.DoesNotContain(id, platform.Armed.Keys);
        var remaining = Assert.Single(schedules.All());
        Assert.Equal(remaining.Id, Assert.Single(vm.Rows).Entry.Schedule?.Id);
        Assert.Equal(remaining.Id, Assert.Single(platform.Armed).Key);

        void AskToDelete()
        {
            vm.DeleteCommand.Execute(vm.Rows.Single(r => r.Entry.Schedule?.Id == id));
            Assert.True(vm.IsDialogOpen);
            Assert.Equal(calls, platform.Calls);
            Assert.NotNull(schedules.Find(id));
        }
    }

    sealed class FakePlatform : IScheduleBackend, IPowerController, ILog
    {
        public Dictionary<Guid, DateTimeOffset> Armed { get; } = [];
        public int Calls { get; private set; }
        public int PowerCalls { get; private set; }
        public bool RejectRegistration { get; set; }

        public void Register(Schedule schedule, DateTimeOffset runAt)
        {
            Calls++;
            if (RejectRegistration) throw new InvalidOperationException("Simulated registration failure");
            Armed[schedule.Id] = runAt;
        }

        public void Unregister(Guid scheduleId)
        {
            Calls++;
            Armed.Remove(scheduleId);
        }

        public void Write(string message) { }
        public void Shutdown() => PowerCalls++;
        public void Restart() => PowerCalls++;
        public void Sleep() => PowerCalls++;
        public void Hibernate() => PowerCalls++;
        public void TurnDisplayOn() => PowerCalls++;
    }
}
