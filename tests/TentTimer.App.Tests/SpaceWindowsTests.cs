using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.VisualTree;
using TentTimer.App.Advanced;
using TentTimer.App.ShutdownAudit;
using TentTimer.App.Space;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;
#if WINDOWS
using TentTimer.App.Interaction;
using TentTimer.Platform.Windows;
#endif

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    static void SpaceScheduleExamples(AppServices services)
    {
        Assert.IsType<DryRunPowerController>(services.Power);
        Schedule[] plans =
        [
            new() { Name = "晨间唤醒", Action = PowerAction.Wake, Time = new(7, 30) },
            new() { Name = "午休", Action = PowerAction.Sleep, Time = new(12, 20), Recurrence = Recurrence.Weekdays },
            new() { Name = "下午开工", Action = PowerAction.Wake, Time = new(13, 20), Recurrence = Recurrence.Weekdays },
            new() { Name = "下班关机", Action = PowerAction.Shutdown, Time = new(18, 0), Recurrence = Recurrence.Weekdays, Enabled = false }
        ];
        foreach (var plan in plans) Assert.Empty(services.Schedules.Save(plan));
    }

    static void CheckSpaceWindow(Window window, string name)
    {
        Flush(window);
        Assert.Equal(Appearance.SpaceVariant, window.ActualThemeVariant);
        Assert.Contains("space", window.Classes);
        var sky = Assert.Single(window.GetVisualDescendants().OfType<SpaceBackdrop>());
        Assert.True(sky.HasResources);
        Assert.False(sky.IsTicking);
        Assert.False(sky.IsHitTestVisible);
        Assert.InRange(sky.Bounds.Width, window.Bounds.Width - 2, window.Bounds.Width + 2);
        Assert.InRange(sky.Bounds.Height, window.Bounds.Height - 2, window.Bounds.Height + 2);
        SpaceFrame(window, name);
    }

    [Fact]
    public Task Space_main_pages_selectors_editors_and_notifications_share_the_sky() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder, new(false, true, true, true, true, true) { RtcFromHibernate = true });
        SpaceScheduleExamples(services);
        using var vm = ThemeModel(services);
        vm.NavigateCommand.Execute("About");
        Assert.True(vm.UnlockSpace());
        vm.ChooseThemeCommand.Execute("Space");
        vm.NavigateCommand.Execute("All");
        var w = new MainWindow { Width = 1200, Height = 800, DataContext = vm };
        w.Show();
        try
        {
            Flush(w);
            if (vm.IsDialogOpen) Click(w, w.ConfirmDialog);
            w.MouseMove(new Point(1, 1));
            CheckSpaceWindow(w, "overview");
            Assert.Equal(4, vm.Rows.Count);
            vm.EditCommand.Execute(vm.Rows[1]);
            Flush(w);
            Assert.True(vm.IsEditorOpen);
            Get<TextBox>(w.Editor, "ScheduleName").Focus();
            CheckSpaceWindow(w, "edit");
            vm.CancelEditCommand.Execute(null);
            Flush(w);
            Assert.False(vm.IsEditorOpen);
            vm.NewScheduleCommand.Execute(ActionStyle.Of(PowerAction.Wake));
            vm.AtCommand.Execute("08:00");
            CheckSpaceWindow(w, "create");
            Press(w, PhysicalKey.Escape);
            Assert.True(vm.Dialog?.IsDiscardEditor);
            CheckSpaceWindow(w, "dialog");
            Click(w, w.ConfirmDialog);
            Assert.False(vm.IsEditorOpen);

            int flashes = 0;
            vm.ScheduleCompleted += () => flashes++;
            var history = new JsonHistoryStore(Path.Combine(services.DataDirectory, "history.json"));
            var run = new RunRecord { Action = PowerAction.Wake, RanAt = services.Schedules.Now, Name = "晨间唤醒" };
            history.Save([run with { Outcome = RunOutcome.Failed }]);
            vm.NavigateCommand.Execute("Upcoming");
            Assert.Equal(0, flashes);
            history.Save([run with { Id = Guid.NewGuid(), Outcome = RunOutcome.DryRun }]);
            foreach (var page in new[] { "Past", "Upcoming", "Settings", "Advanced", "About" })
            {
                vm.NavigateCommand.Execute(page);
                Flush(w);
                Assert.Equal(page, vm.Page);
                CheckSpaceWindow(w, page.ToLowerInvariant());
            }
            Assert.Equal(1, flashes);
            vm.Notice = UiText.Get("GotIt");
            Assert.True(vm.ShowNotification);
            CheckSpaceWindow(w, "toast");
            vm.NavigateCommand.Execute("Settings");
            w.Width = 420;
            w.Height = 620;
            w.SetRenderScaling(1.5);
            CheckSpaceWindow(w, "narrow");
            Assert.Equal(4, backend.Calls);
        }
        finally { w.Close(); }
    });

#if WINDOWS
    [Fact]
    public Task Space_auxiliary_windows_inherit_theme_and_release_background_on_close() => session.Run(folder =>
    {
        var (services, time, backend, _) = Fixture(folder);
        var preset = new WakePreset
        {
            Name = "晨间准备", Steps = [new() { Kind = StepKind.Delay, DelayMs = 2500 },
                new() { Kind = StepKind.Website, Target = "https://example.org" }]
        };
        AutomationFeature.Store(services).Save(new() { Options = new() { WakeEnabled = true }, Presets = [preset] });
        services.Settings = services.Settings with { SpaceUnlocked = true, Theme = "Space" };
        using var vm = ThemeModel(services);
        void Check(Window window, string name, Action? extra = null)
        {
            window.Show();
            var sky = Assert.Single(window.GetVisualDescendants().OfType<SpaceBackdrop>());
            try
            {
                CheckSpaceWindow(window, name);
                extra?.Invoke();
            }
            finally { window.Close(); }
            Assert.False(window.IsVisible);
            Assert.False(sky.HasResources);
            Assert.False(sky.IsTicking);
        }

        var presets = new PresetWindow(vm, false, null, false);
        Check(presets, "library", () =>
        {
            HitFeature(presets, "EditPreset" + preset.Id.ToString("N"));
            CheckSpaceWindow(presets, "preset");
            var answer = AdvancedUi.Confirm(presets, Words.Get("Adv.Unsaved"), Words.Get("Adv.UnsavedBody"),
                Words.Get("Adv.Drop"), true);
            var question = OwnedDialog<Window>(presets);
            CheckSpaceWindow(question, "question");
            HitFeature(question, "CancelAction");
            PumpUntil(() => answer.IsCompleted);
            Assert.False(answer.GetAwaiter().GetResult());
        });
        Check(new StepWindow(preset.Steps[0]), "step");
        var archive = new ShutdownArchive(services.DataDirectory);
        archive.SaveOptions(new() { Detect = true });
        var entry = ExampleLog(archive, services.Log);
        var history = new AuditHistory(archive);
        Check(history, "log", () =>
        {
            WaitForAudit(history, () => history.GetVisualDescendants().OfType<Button>()
                .Any(b => b.Name == "AuditDelete" + entry.Id.ToString("N")));
            CheckSpaceWindow(history, "log");
        });
        Check(new AuditReminderWindow(archive, entry), "reminder");
        Check(new AutomationHistory(services), "automation");
        Check(new ActivityDialog(new Schedule { Name = "维护", Action = PowerAction.Restart },
            new PowerReminder(TimeSpan.FromSeconds(75), true), time, dryRun: true), "countdown");
        Check(new RecorderPicker(true, () => Task.FromResult<IReadOnlyList<AppChoice>>([])), "picker");
        Check(new RecorderToolbar(), "toolbar");
        var preview = new WakePreset { Name = "延时测试", Steps = [new() { Kind = StepKind.Delay, DelayMs = 15000 }] };
        var request = new AutomationRequest(preview, new AutomationOptions { WakeEnabled = true }, RunMode.Test, true);
        var panel = new RunPanel(new AutomationJob(services, Guid.Empty, request));
        panel.Show();
        try
        {
            CheckSpaceWindow(panel, "run");
            HitFeature(panel, "EmergencyStop");
            PumpUntil(() => !panel.IsVisible);
            Assert.Equal(RunStatus.Cancelled, panel.Result?.Status);
            Check(new RunResults(Assert.IsType<AutomationRun>(panel.Result), preview), "result");
        }
        finally { panel.Close(); }
        Assert.Equal(0, backend.Calls);
    });
#endif

    [Fact]
    public Task Space_frame_clock_sleeps_out_of_view_and_throttles_when_unfocused() => session.Run(_ =>
    {
        var sky = new SpaceBackdrop();
        try
        {
            sky.SetState(true, true, true, true);
            Assert.True(sky.IsTicking);
            Assert.Equal(TimeSpan.FromMilliseconds(SpaceTiming.ActiveMs), sky.Interval);
            PumpUntil(() => sky.Interval == TimeSpan.FromMilliseconds(SpaceTiming.IdleMs));
            Assert.Equal(SpaceTiming.ActiveMs, SpaceTiming.Cadence(true, true));
            Assert.Equal(SpaceTiming.IdleMs, SpaceTiming.Cadence(true, false));
            Assert.Equal(SpaceTiming.InactiveMs, SpaceTiming.Cadence(false, true));
            sky.Follow(new Point(120, 180));
            Assert.Equal(TimeSpan.FromMilliseconds(SpaceTiming.ActiveMs), sky.Interval);
            sky.SetState(true, true, false, true);
            Assert.True(sky.IsTicking);
            Assert.Equal(TimeSpan.FromMilliseconds(SpaceTiming.InactiveMs), sky.Interval);
            sky.Follow(new Point(120, 180));
            Assert.Equal(TimeSpan.FromMilliseconds(SpaceTiming.InactiveMs), sky.Interval);
            sky.SetState(true, true, true, false);
            Assert.False(sky.IsTicking);
            Assert.True(sky.HasResources);
            sky.SetState(true, false, true, true);
            Assert.False(sky.IsTicking);
            Assert.False(sky.HasResources);
            sky.SetState(true, true, true, true);
            sky.SetState(false, true, true, true);
            PumpUntil(() => !sky.IsTicking);
            Assert.False(sky.HasResources);
            Assert.False(sky.IsVisible);
        }
        finally { sky.Release(); }
    });
}
