using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Theory]
    [InlineData(PowerAction.Shutdown, "zh-Hans", 1200, 1.25)]
    [InlineData(PowerAction.Restart, "zh-Hans", 420, 2)]
    [InlineData(PowerAction.Restart, "de", 440, 1.5)]
    [InlineData(PowerAction.Shutdown, "en", 480, 1)]
    public Task Power_choice_is_per_save_with_safe_focus_cancel_and_revocation(
        PowerAction action, string language, int width, double scale) => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var schedules = services.Schedules;
        Assert.Empty(schedules.Save(new() { Action = PowerAction.Wake, Time = new(7, 0), Name = "Wake" }));
        using var vm = new MainViewModel(services, new Updater(services.Log));
        vm.SelectedLanguage = UiText.Preference(language);
        if (action == PowerAction.Restart) vm.SelectedTheme = ThemeChoice.Dark;
        var window = new MainWindow { Width = width, Height = width > 600 ? 800 : 600, DataContext = vm };
        window.Show();
        window.SetRenderScaling(scale);
        try
        {
            Flush(window);
            vm.NewScheduleCommand.Execute(ActionStyle.Of(action));
            vm.AtCommand.Execute("07:40");
            vm.PickDaysCommand.Execute("daily");
            Flush(window);
            Click(window, window.Editor.SaveButton);
            VerifyDialog();
            Capture(window, $"choice-{action}-{language}-{width}", scale);
            Press(window, PhysicalKey.S, RawInputModifiers.Control);
            Assert.Equal(1, backend.Calls);
            Press(window, PhysicalKey.Escape);
            Assert.True(vm.IsEditorOpen && !vm.IsDialogOpen);
            Assert.Equal(new TimeSpan(7, 40, 0), vm.Time);

            Save();
            Click(window, window.CloseDialogButton);
            Assert.True(vm.IsEditorOpen && !vm.IsDialogOpen);
            Assert.Single(schedules.All());
            Save();
            Click(window, window.DismissDialog);
            Assert.True(vm.IsEditorOpen && !vm.IsDialogOpen);
            Assert.Equal(1, backend.Calls);
            Save();
            Click(window, window.SaveOrdinaryAction);
            Assert.False(vm.IsEditorOpen || vm.IsDialogOpen);
            var created = Assert.Single(schedules.All(), s => s.Action == action);
            Assert.Null(created.LockedRetryFor);
            Assert.Equal(2, backend.Calls);

            Edit();
            Save();
            Click(window, window.ConfirmDialog);
            Assert.False(vm.IsEditorOpen || vm.IsDialogOpen);
            Assert.Equal(action, schedules.Find(created.Id)!.LockedRetryFor);
            Assert.Contains(UiText.Get(action == PowerAction.Restart ? "LockedRestartTag" : "LockedShutdownTag"),
                vm.Rows.Single(r => r.Entry.Schedule?.Id == created.Id).Summary);
            Capture(window, $"approved-{action}-{language}-{width}", scale);

            Edit();
            Save();
            Press(window, PhysicalKey.Escape);
            Assert.True(schedules.Find(created.Id)!.AllowsLockedRetry);
            Save();
            Click(window, window.SaveOrdinaryAction);
            Assert.Null(schedules.Find(created.Id)!.LockedRetryFor);

            Edit();
            vm.SelectedAction = ActionStyle.Of(action == PowerAction.Shutdown ? PowerAction.Restart : PowerAction.Shutdown);
            Save();
            Click(window, window.ConfirmDialog);
            Assert.NotEqual(action, schedules.Find(created.Id)!.LockedRetryFor);
            Assert.True(schedules.Find(created.Id)!.AllowsLockedRetry);
            Edit();
            vm.SelectedAction = ActionStyle.Of(PowerAction.Sleep);
            Press(window, PhysicalKey.S, RawInputModifiers.Control);
            Assert.False(vm.IsDialogOpen || vm.IsEditorOpen);
            Assert.Null(schedules.Find(created.Id)!.LockedRetryFor);
            Assert.Equal(2, schedules.All().Count);
            Assert.Equal(6, backend.Calls);

            void Edit()
            {
                vm.EditCommand.Execute(vm.Rows.Single(r => r.Entry.Schedule?.Id == created.Id));
                Flush(window);
            }
            void Save()
            {
                Press(window, PhysicalKey.S, RawInputModifiers.Control);
                VerifyDialog();
            }
            void VerifyDialog()
            {
                Assert.True(vm.IsEditorOpen && vm.Dialog?.IsPowerChoice == true);
                Assert.True(window.DismissDialog.IsFocused);
                Assert.Equal(UiText.Get(vm.SelectedAction.Action == PowerAction.Restart ? "LockedRestartTitle" :
                    "LockedShutdownTitle"), vm.Dialog!.Title);
                Assert.Contains("1271", vm.Dialog.Message);
                Assert.True(window.SaveOrdinaryAction.IsEffectivelyVisible);
                foreach (var button in new[] { window.SaveOrdinaryAction, window.DismissDialog, window.ConfirmDialog })
                    _ = Centre(window, button);
            }
        }
        finally { window.Close(); }
    });

    [Theory]
    [InlineData(PowerAction.Shutdown, "LockedShutdownFailed")]
    [InlineData(PowerAction.Restart, "LockedRestartFailed")]
    public Task Old_history_explains_1271_without_rewriting_the_record(PowerAction action, string key) => session.Run(folder =>
    {
        var (services, time, backend, _) = Fixture(folder);
        const string reason = "Windows rejected the power request (1271)";
        services.Schedules.Record(new() { Name = "Old", Action = action, Outcome = RunOutcome.Failed,
            Detail = reason, ScheduledFor = time.GetUtcNow(), RanAt = time.GetUtcNow() });
        using var vm = new MainViewModel(services, new Updater(services.Log));
        Assert.Contains(UiText.Get(key), Assert.Single(vm.Rows).DetailText);
        Assert.Equal(reason, Assert.Single(services.Schedules.History()).Detail);
        Assert.Equal(0, backend.Calls);
    });
}
