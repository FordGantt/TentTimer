#if WINDOWS
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    static readonly PowerCapabilities TimersOn = new(true, false, true, true, false, true);
    static readonly PowerCapabilities TimersOff = TimersOn with { WakeTimersOnAc = false };

    sealed class TimerProbe(PowerCapabilities current) : ICapabilityProbe
    {
        public PowerCapabilities Current = current;
        public bool Denied;
        public PowerCapabilities Probe() => Denied ? throw new UnauthorizedAccessException() : Current;
    }

    static (MainWindow Window, MainViewModel Model) OpenGuideWindow(AppServices services, TimerProbe probe,
        int width = 940, int height = 665, double scale = 1)
    {
        services.WakeProbe = probe;
        var window = new MainWindow { Width = width, Height = height };
        var model = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = model;
        window.Show();
        window.SetRenderScaling(scale);
        Flush(window);
        return (window, model);
    }

    static Schedule OldWake(bool enabled = true) => new()
    {
        Action = PowerAction.Wake, Name = "Morning", Time = new(8, 30), Enabled = enabled
    };

    [Theory]
    [InlineData("zh-Hans", 950, 700, 1.0)]
    [InlineData("zh-Hans", 430, 480, 2.0)]
    [InlineData("de", 520, 540, 1.5)]
    [InlineData("ar", 510, 600, 1.25)]
    public Task ModernStandby_switch_changes_only_the_sleep_path_and_the_guide(
        string language, int width, int height, double scale) => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        services.Settings = services.Settings with { Language = language };
        UiText.SetLanguage(language);
        var (window, vm) = OpenGuideWindow(services, new(TimersOn), width, height, scale);
        var path = Path.Combine(services.DataDirectory, "settings.json");
        try
        {
            vm.NavigateCommand.Execute("Settings");
            Assert.True(vm.ShowModernStandby);
            Assert.False(vm.SettingModernStandby);
            HitFeature(window, "ModernStandbySwitch");
            Assert.True(vm.SettingModernStandby);
            Assert.True(AppSettings.Load(path).UseModernStandby);
            window.GetVisualDescendants().OfType<ModernStandbyOption>().Single(c => c.IsEffectivelyVisible).BringIntoView();
            Capture(window, $"native-{language}-{width}", scale);
            HitFeature(window, "SettingsWakeHelp");
            Assert.Contains(UiText.Get("ModernStandbyOn"), vm.Dialog!.Message);
            Assert.DoesNotContain(UiText.Get("UseHibernate"), vm.Dialog.Message);
            HitFeature(window, "CloseDialogButton");
            HitFeature(window, "ModernStandbySwitch");
            Assert.False(AppSettings.Load(path).UseModernStandby);
            Assert.False(vm.SettingModernStandby);
            Assert.Equal(0, backend.Calls);
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task ModernStandby_cannot_be_enabled_when_unsupported() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var (window, vm) = OpenGuideWindow(services, new(TimersOn with { ModernStandby = false }));
        try
        {
            Assert.False(vm.ShowModernStandby);
            vm.SettingModernStandby = true;
            Assert.False(vm.SettingModernStandby);
            Assert.False(services.Settings.UseModernStandby);
            Assert.Equal(0, backend.Calls);
        }
        finally { window.Close(); }
    });

    [Theory]
    [InlineData("zh-Hans", 950, 700, 1.0)]
    [InlineData("zh-Hans", 430, 480, 2.0)]
    [InlineData("de", 520, 540, 1.5)]
    [InlineData("ar", 510, 600, 1.25)]
    public Task WakeGuide_displays_timer_evidence_separately_from_scheduling_and_failures(
        string language, int width, int height, double scale) => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        services.Settings = services.Settings with { Language = language };
        UiText.SetLanguage(language);
        var (window, vm) = OpenGuideWindow(services, new(TimersOn), width, height, scale);
        try
        {
            var slot = new WakeSlot(Guid.NewGuid(), services.Schedules.Now.ToLocalTime().Date.AddDays(1).AddHours(7));
            var state = new WakeHealth(slot, RegistrationState.Ready, TimerEvidence.AccessRequired,
                ResumeRequest.Accepted, false);
            vm.SetWakeHealth(state);
            Assert.False(vm.HasWakeNotes);
            Assert.False(vm.IsDialogOpen);
            vm.NavigateCommand.Execute("Settings");
            HitFeature(window, "SettingsWakeHelp");
            Assert.True(vm.ShowWakeDiagnostics);
            Assert.Contains(UiText.Get("WakeRegistered"), vm.WakeDiagnostics);
            Assert.Contains(UiText.Get("WakeAccess"), vm.WakeDiagnostics);
            Assert.DoesNotContain(UiText.Get("WakeListed"), vm.WakeDiagnostics);
            Assert.Contains(UiText.Get("WakeBackup"), vm.WakeDiagnostics);
            Capture(window, $"timer-status-{language}-{width}", scale);
            vm.SetWakeHealth(state with { Evidence = TimerEvidence.NotListed, Backup = ResumeRequest.Unsupported });
            Flush(window);
            Assert.True(vm.ShowDialogWakeAlert);
            Assert.Contains(UiText.Get("WakeUnlisted"), vm.WakeMessage);
            Assert.Contains(UiText.Get("WakeBackupFailed"), vm.WakeMessage);
            Capture(window, $"timer-warning-{language}-{width}", scale);
            HitFeature(window, "ConfirmDialog");
            Assert.True(services.WakeGuide.Acknowledged);
            Assert.True(vm.HasWakeNotes);
            vm.SetWakeHealth(state with { Evidence = TimerEvidence.Listed });
            Assert.False(vm.HasWakeNotes);
            Assert.False(vm.IsDialogOpen);
            Assert.Equal(0, backend.Calls);
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task ModernStandby_sleep_only_machine_does_not_claim_S4_is_active() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var (window, vm) = OpenGuideWindow(services, new(TimersOn with { Hibernate = false, RtcFromHibernate = false }));
        try
        {
            vm.NavigateCommand.Execute("Settings");
            Assert.Equal(UiText.Get("NoHibernate"), vm.ModernStandbyExplanation);
            Assert.True(vm.HasWakeNotes);
            HitFeature(window, "ModernStandbySwitch");
            Assert.Equal(UiText.Get("ModernStandbyOn"), vm.ModernStandbyExplanation);
            Assert.False(vm.HasWakeNotes);
            Assert.Equal(0, backend.Calls);
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task ModernStandby_custom_theme_shows_late_resume_evidence_without_changing_plans() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        services.Settings = services.Settings with { UseModernStandby = true };
        ThemeStore.Commit(services, ThemeProfile.Default with { BaseTheme = ThemeChoice.Dark });
        var now = services.Schedules.Now;
        var due = now.AddMinutes(-5);
        services.Schedules.Record(new RunRecord { Action = PowerAction.Wake, UseActionName = true,
            ScheduledFor = due, RanAt = due.AddSeconds(216), Outcome = RunOutcome.Done,
            Detail = "The computer was already awake" });
        Assert.Equal(1, services.Schedules.CorrectLateWakeHistory(new(due.AddMinutes(-6), due.AddSeconds(214))));
        var (window, vm) = OpenGuideWindow(services, new(TimersOn), 920, 640, 1.25);
        try
        {
            Assert.True(vm.IsCustomTheme);
            Assert.True(vm.SettingModernStandby);
            var message = UiText.Get("WakeResumedLate");
            Assert.Contains(message, vm.WakeMessage);
            Assert.Equal(UiText.Get("LastWake"), vm.WakeTitle);
            vm.NavigateCommand.Execute(MainViewModel.FilterPast);
            var row = Assert.Single(vm.Rows);
            Assert.Equal(due, row.Entry.When);
            Assert.Equal(message, row.DetailText);
            Capture(window, "native-late-history", 1.25);
            vm.NavigateCommand.Execute("Settings");
            HitFeature(window, "SettingsWakeHelp");
            Assert.True(vm.ShowDialogWakeAlert);
            Assert.Contains(UiText.Get("ModernStandbyOn"), vm.Dialog!.Message);
            Capture(window, "native-late-warning", 1.25);
            HitFeature(window, "CloseDialogButton");
            vm.SetWakeHealth(new(new WakeSlot(Guid.NewGuid(), now.AddDays(1)), RegistrationState.Ready,
                TimerEvidence.NotListed, ResumeRequest.Unsupported, false));
            Assert.Equal(UiText.Get("WakeLimited"), vm.WakeTitle);
            Assert.Contains(message, vm.WakeMessage);
            HitFeature(window, "ModernStandbySwitch");
            Assert.False(vm.SettingModernStandby);
            Assert.True(vm.IsCustomTheme);
            Assert.Equal(0, backend.Calls);
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task WakeGuide_new_drafts_failures_and_non_wake_saves_cannot_consume_the_introduction() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var (window, vm) = OpenGuideWindow(services, new(TimersOn));
        try
        {
            Assert.False(vm.IsDialogOpen);
            Assert.False(vm.HasWakeNotes);
            vm.NewScheduleCommand.Execute(null);
            vm.SelectedAction = ActionStyle.Of(PowerAction.Sleep);
            vm.SelectedAction = ActionStyle.Of(PowerAction.Wake);
            vm.CancelEditCommand.Execute(null);
            Assert.False(vm.IsDialogOpen);
            vm.NewScheduleCommand.Execute(ActionStyle.Of(PowerAction.Restart));
            vm.SaveCommand.Execute(null);
            Assert.False(vm.IsDialogOpen);
            vm.NewScheduleCommand.Execute(ActionStyle.Of(PowerAction.Wake));
            vm.Time = null;
            vm.SaveCommand.Execute(null);
            Assert.True(vm.HasError);
            Assert.False(vm.IsDialogOpen);
            vm.Time = new TimeSpan(8, 0, 0);
            vm.IsActive = false;
            vm.SaveCommand.Execute(null);
            Assert.False(vm.IsDialogOpen);
            Assert.False(services.WakeGuide.Offered);
            Assert.Equal(1, backend.Registrations);

            var sleeping = vm.Rows.Single(r => r.IsPaused);
            vm.ToggleCommand.Execute(sleeping);
            Flush(window);
            Assert.True(vm.Dialog?.IsWakeGuide);
            Assert.Contains(UiText.Get("WakeScope"), vm.Dialog!.Message);
            Assert.Contains(UiText.Get("UseHibernate"), vm.Dialog.Message);
            Assert.False(vm.ShowDialogWakeAlert);
            Assert.False(services.WakeGuide.Acknowledged);
            Capture(window, "wake-guide-first");
            HitFeature(window, "ConfirmDialog");
            Assert.False(vm.IsDialogOpen);
            Assert.True(new WakeTimerGuide(services.DataDirectory).Acknowledged);
            Assert.False(vm.HasWakeNotes);
            Assert.Equal(2, backend.Registrations);

            var wake = vm.Rows.Single(r => r.Entry.Schedule?.Action == PowerAction.Wake);
            vm.ToggleCommand.Execute(wake);
            vm.ToggleCommand.Execute(vm.Rows.Single(r => r.IsPaused));
            vm.NewScheduleCommand.Execute(ActionStyle.Of(PowerAction.Wake));
            vm.SaveCommand.Execute(null);
            Assert.False(vm.IsDialogOpen);
        }
        finally { window.Close(); }

        var (restart, _, fresh, _) = Fixture(folder);
        var (reopened, restored) = OpenGuideWindow(restart, new(TimersOn));
        try
        {
            Assert.True(restart.WakeGuide.Acknowledged);
            Assert.False(restored.IsDialogOpen);
            Assert.False(restored.HasWakeNotes);
            Assert.Equal(0, fresh.Calls);
        }
        finally { reopened.Close(); }
    });

    [Fact]
    public Task WakeGuide_legacy_plans_prompt_once_in_foreground_and_dismiss_is_not_acceptance() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        Assert.Empty(services.Schedules.Save(OldWake()));
        var probe = new TimerProbe(TimersOn);
        var (window, vm) = OpenGuideWindow(services, probe);
        try
        {
            Assert.True(vm.Dialog?.IsWakeGuide);
            HitFeature(window, "CloseDialogButton");
            Assert.False(vm.IsDialogOpen);
            vm.WakeWindowActivated();
            Assert.False(vm.IsDialogOpen);
            vm.NavigateCommand.Execute("Settings");
            HitFeature(window, "SettingsWakeHelp");
            Assert.True(vm.Dialog?.IsWakeGuide);
            Press(window, PhysicalKey.Escape);
            Assert.False(vm.IsDialogOpen);
            Assert.False(new WakeTimerGuide(services.DataDirectory).Acknowledged);
            HitFeature(window, "SettingsWakeHelp");
            Assert.True(vm.IsDialogOpen);
            Assert.Equal(1, backend.Calls);
        }
        finally { window.Close(); }
        Assert.False(new WakeTimerGuide(services.DataDirectory).Acknowledged);

        var (restarted, _, fresh, _) = Fixture(folder);
        var (second, restored) = OpenGuideWindow(restarted, probe);
        try
        {
            Assert.True(restored.Dialog?.IsWakeGuide);
            HitFeature(second, "ConfirmDialog");
            Assert.False(restored.IsDialogOpen);
            Assert.True(new WakeTimerGuide(restarted.DataDirectory).Acknowledged);
            Assert.Equal(0, fresh.Calls);
        }
        finally { second.Close(); }
    });

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public Task WakeGuide_system_off_to_on_transition_is_detected_even_across_restart_without_plans(bool restart) =>
        session.Run(folder =>
        {
            var (services, _, backend, _) = Fixture(folder);
            var probe = new TimerProbe(TimersOff);
            var (window, vm) = OpenGuideWindow(services, probe);
            try
            {
                Assert.False(vm.IsDialogOpen);
                Assert.True(services.WakeGuide.PreviouslyDisabled);
                Assert.True(vm.HasWakeNotes);
                HitFeature(window, "WakeBadge");
                Assert.False(vm.Dialog!.IsWakeGuide);
                Assert.Contains(UiText.Get("WakeDisabled"), vm.Dialog.Message);
                HitFeature(window, "ConfirmDialog");
                Assert.False(services.WakeGuide.Acknowledged);
                Assert.True(vm.HasWakeNotes);
                probe.Current = TimersOff with { ImportantTimersOnly = true };
                vm.WakeWindowActivated();
                Flush(window);
                Assert.True(vm.HasWakeNotes);
                Assert.False(vm.IsDialogOpen);
                HitFeature(window, "WakeBadge");
                Assert.Contains(UiText.Get("WakeImportantOnly"), vm.Dialog!.Message);
                Assert.DoesNotContain(UiText.Get("WakeDisabled"), vm.Dialog.Message);
                HitFeature(window, "ConfirmDialog");
                Assert.False(services.WakeGuide.Acknowledged);
                if (restart)
                {
                    window.Close();
                    services = Fixture(folder).services;
                    probe.Current = TimersOn;
                    (window, vm) = OpenGuideWindow(services, probe);
                }
                else
                {
                    probe.Current = TimersOn;
                    vm.WakeWindowActivated();
                    Flush(window);
                }
                Assert.True(vm.Dialog?.IsWakeGuide);
                HitFeature(window, "ConfirmDialog");
                Assert.False(vm.IsDialogOpen);
                foreach (var state in new[] { TimersOff, TimersOn with { OnAcPower = false }, TimersOn })
                {
                    probe.Current = state;
                    vm.WakeWindowActivated();
                    Assert.False(vm.IsDialogOpen);
                    Assert.Equal(state != TimersOn, vm.HasWakeNotes);
                }
                Assert.True(new WakeTimerGuide(services.DataDirectory).Acknowledged);
                Assert.Empty(services.Schedules.All());
                Assert.Equal(0, backend.Calls);
            }
            finally { window.Close(); }
        });

    [Fact]
    public Task WakeGuide_access_failure_does_not_fake_an_off_to_on_transition() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var probe = new TimerProbe(TimersOn) { Denied = true };
        var (window, vm) = OpenGuideWindow(services, probe);
        try
        {
            Assert.Contains(UiText.Get("WakeCheckUnavailable"), vm.WakeNotes);
            Assert.DoesNotContain(UiText.Get("WakeDisabled"), vm.WakeNotes);
            Assert.False(services.WakeGuide.PreviouslyDisabled);
            probe.Denied = false;
            vm.WakeWindowActivated();
            Assert.False(vm.IsDialogOpen);
            Assert.False(vm.HasWakeNotes);
            Assert.Equal(0, backend.Calls);
        }
        finally { window.Close(); }
    });
    [Theory]
    [InlineData("zh-Hans", 420, 480, 2.0)]
    [InlineData("ru", 680, 540, 1.5)]
    [InlineData("ar", 470, 500, 1.25)]
    public Task WakeGuide_editor_is_modal_without_mutating_its_draft_and_keeps_real_errors(string language,
        int width, int height, double scale) => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        services.Settings = services.Settings with { Language = language };
        UiText.SetLanguage(language);
        var (window, vm) = OpenGuideWindow(services, new(TimersOff), width, height, scale);
        try
        {
            vm.NewScheduleCommand.Execute(ActionStyle.Of(PowerAction.Sleep));
            vm.Name = "Keep this name";
            vm.SelectedAction = ActionStyle.Of(PowerAction.Wake);
            Assert.False(vm.IsDialogOpen);
            Assert.True(vm.ShowWakeWarning);
            HitFeature(window, "EditorWakeHelp");
            Assert.True(vm.Dialog?.IsWakeGuide);
            Assert.True(vm.ShowDialogWakeAlert);
            Capture(window, "wake-guide-editor-" + language);
            Press(window, PhysicalKey.S, RawInputModifiers.Control);
            Assert.True(vm.IsDialogOpen);
            Assert.Equal(0, backend.Calls);
            Press(window, PhysicalKey.Escape);
            Assert.False(vm.IsDialogOpen);
            Assert.True(vm.IsEditorOpen);
            Assert.Equal("Keep this name", vm.Name);
            Assert.False(services.WakeGuide.Acknowledged);
            HitFeature(window, "EditorWakeHelp");
            HitFeature(window, "ConfirmDialog");
            Assert.True(services.WakeGuide.Acknowledged);
            Assert.True(vm.IsEditorOpen);
            Assert.True(vm.ShowWakeWarning);
            Assert.Equal("Keep this name", vm.Name);
            HitFeature(window, "SaveButton");
            Assert.False(vm.IsDialogOpen);
            Assert.True(vm.HasWakeNotes);
            Assert.Equal(1, backend.Registrations);
            // Dismiss the save snackbar before bringing a settings row to the bottom edge.
            Press(window, PhysicalKey.Escape);
            vm.NavigateCommand.Execute("Settings");
            HitFeature(window, "SettingsWakeHelp");
            Assert.True(vm.Dialog?.IsWakeGuide);
            HitFeature(window, "CloseDialogButton");
            Assert.True(services.WakeGuide.Acknowledged);
            Capture(window, "wake-guide-settings-" + language);
        }
        finally { window.Close(); }
    });

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public Task WakeGuide_custom_layout_retains_settings_access_after_hide_or_move(bool hide) => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var layout = hide ? LayoutOperations.Hide(LayoutRegistry.Default, "wakeInfo") :
            LayoutOperations.Move(LayoutRegistry.Default, "wakeInfo", LayoutPage.Home, "clock");
        ThemeStore.Commit(services, ThemeProfile.Default with { Modules = layout, BaseTheme = ThemeChoice.Dark });
        var (window, vm) = OpenGuideWindow(services, new(TimersOn), 420, 480, 2);
        try
        {
            if (!hide)
            {
                HitFeature(window, "SettingsWakeHelp");
                Assert.True(vm.Dialog?.IsWakeGuide);
                Press(window, PhysicalKey.Escape);
            }
            vm.NavigateCommand.Execute("Settings");
            HitFeature(window, "WakeSettingsFallback");
            Assert.True(vm.Dialog?.IsWakeGuide);
            Assert.True(vm.ShowStandbyInGuide);
            HitFeature(window, "ModernStandbySwitch");
            Assert.True(vm.SettingModernStandby);
            Assert.Contains(UiText.Get("ModernStandbyOn"), vm.Dialog!.Message);
            HitFeature(window, "ConfirmDialog");
            Assert.True(services.WakeGuide.Acknowledged);
            Assert.True(vm.IsCustomTheme);
            Assert.Equal(0, backend.Calls);
            Capture(window, "wake-guide-custom-" + hide);
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task WakeGuide_failed_schedule_save_or_failed_acknowledgement_does_not_claim_success() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var (window, vm) = OpenGuideWindow(services, new(TimersOn));
        try
        {
            var path = Path.Combine(services.DataDirectory, "schedules.json");
            File.WriteAllText(path, "[]");
            vm.NewScheduleCommand.Execute(ActionStyle.Of(PowerAction.Wake));
            using (File.Open(path, FileMode.Open, FileAccess.Read, FileShare.Read))
                vm.SaveCommand.Execute(null);
            Assert.Equal(1, backend.Registrations);
            Assert.Equal(2, backend.Calls); // Unregister the orphan after a failed atomic swap.
            Assert.Empty(services.Schedules.All());
            Assert.Empty(Directory.GetFiles(services.DataDirectory, "schedules.json.*.tmp"));
            Assert.True(vm.IsEditorOpen);
            Assert.True(vm.HasError);
            Assert.False(vm.IsDialogOpen);
            Assert.False(services.WakeGuide.Offered);
            Assert.False(services.WakeGuide.Acknowledged);
            vm.CancelEditCommand.Execute(null);
            Directory.CreateDirectory(Path.Combine(services.DataDirectory, "wake-timer-guide.state"));
            vm.NavigateCommand.Execute("Settings");
            HitFeature(window, "SettingsWakeHelp");
            HitFeature(window, "ConfirmDialog");
            Assert.False(vm.IsDialogOpen);
            Assert.True(vm.HasError);
            Assert.False(services.WakeGuide.Acknowledged);
            Assert.False(new WakeTimerGuide(services.DataDirectory).Acknowledged);
        }
        finally { window.Close(); }
    });
}
#endif
