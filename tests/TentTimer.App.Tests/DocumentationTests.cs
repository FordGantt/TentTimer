using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Styling;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    // The documentation uses only the real views, a fixed calendar, a fake scheduler and a log-only power controller.
    [Theory]
    [InlineData("zh-Hans", "zh")]
    [InlineData("en", "en")]
    public Task Documentation_examples_use_isolated_schedules_in_both_themes(string language, string suffix) =>
        session.Run(folder =>
        {
            var (services, _, backend, _) = Fixture(folder, new(false, true, true, true, true, true)
            {
                RtcFromHibernate = true,
            });
            var zh = language == "zh-Hans";
            var schedules = services.Schedules;
            Assert.IsType<DryRunPowerController>(services.Power);
            Assert.Empty(schedules.Save(new Schedule { Name = zh ? "晨间唤醒" : "Morning wake",
                Action = PowerAction.Wake, Time = new(7, 30) }));
            Assert.Empty(schedules.Save(new Schedule { Name = zh ? "午休" : "Lunch break",
                Action = PowerAction.Sleep, Time = new(12, 20), Recurrence = Recurrence.Weekdays }));
            Assert.Empty(schedules.Save(new Schedule { Name = zh ? "下午开工" : "Back to work",
                Action = PowerAction.Wake, Time = new(13, 20), Recurrence = Recurrence.Weekdays }));
            Assert.Empty(schedules.Save(new Schedule { Name = zh ? "下班关机" : "End of day",
                Action = PowerAction.Shutdown, Time = new(18, 0), Recurrence = Recurrence.Weekdays, Enabled = false }));

            using var vm = new MainViewModel(services, new Updater(services.Log));
            vm.SelectedLanguage = UiText.Preference(language);
            vm.SettingDryRun = false;
            var window = new MainWindow { Width = 1200, Height = 800, DataContext = vm };
            window.Show();
            try
            {
                Flush(window);
                Assert.True(vm.IsDialogOpen);
                Click(window, Get<Button>(window, "ConfirmDialog"));
                Assert.False(vm.IsDialogOpen);
                window.MouseMove(new Point(1, 1));
                Assert.Equal(4, vm.Rows.Count);
                Assert.Equal("07:30", vm.ClockText);
                Assert.True(vm.Rows[3].IsPaused);
                Assert.Equal(ThemeVariant.Light, window.ActualThemeVariant);
                Capture(window, $"overview-{suffix}");

                vm.SelectedTheme = ThemeChoice.Dark;
                vm.NewScheduleCommand.Execute(ActionStyle.Of(PowerAction.Wake));
                vm.AtCommand.Execute("08:00");
                vm.PickDaysCommand.Execute("weekdays");
                Flush(window);
                Assert.True(vm.IsEditorOpen);
                Assert.Equal(ThemeVariant.Dark, window.ActualThemeVariant);
                Capture(window, $"editor-{suffix}");
                Assert.Equal(4, backend.Calls);
            }
            finally
            {
                window.Close();
            }
        });
}
