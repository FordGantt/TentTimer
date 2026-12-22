using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.VisualTree;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public Task Schedule_sheet_exits_once_without_releasing_the_last_frame_while_visible(bool interruptEntry) =>
        session.Run(folder =>
        {
            var (services, _, backend, _) = Fixture(folder);
            using var vm = new MainViewModel(services, new Updater(services.Log));
            var window = new MainWindow(animateSheet: true) { Width = 1080, Height = 720, DataContext = vm };
            window.Show();
            try
            {
                Flush(window);
                var background = RightSide();
                var layer = window.ModalLayer;
                var sheet = window.EditorSheet;
                var frames = new List<(double Opacity, double Offset)>();
                var exits = 0;
                vm.NewScheduleCommand.Execute(null);
                Flush(window);
                if (!interruptEntry) PumpUntil(() => sheet.Opacity == 1);
                Assert.True(sheet.IsEffectivelyVisible);
                Assert.NotEqual(background, RightSide());

                // Record changes synchronously. A snap-back between the last clock tick and
                // IsVisible=false can be missed by sampling only after the dispatcher is idle.
                void Sample() => frames.Add((layer.Opacity * sheet.Opacity, sheet.RenderTransform!.Value.M31));
                layer.PropertyChanged += (_, e) =>
                {
                    if (e.Property == Visual.IsVisibleProperty && !layer.IsVisible) exits++;
                    if (e.Property == Visual.OpacityProperty && sheet.IsEffectivelyVisible) Sample();
                };
                Sample();
                if (interruptEntry) vm.CancelEditCommand.Execute(null);
                else Click(window, window.SideNavigation.NavSettings);
                vm.CancelEditCommand.Execute(null);
                PumpUntil(() => !vm.IsEditorOpen);
                Assert.Equal(1, exits);
                Assert.Equal((0d, 28d), frames[^1]);
                for (int i = 1; i < frames.Count; ++i)
                {
                    Assert.True(frames[i].Opacity <= frames[i - 1].Opacity);
                    Assert.True(frames[i].Offset >= frames[i - 1].Offset);
                }

                for (int i = 0; i < 4; ++i)
                {
                    Assert.Equal(background, RightSide());
                    Assert.False(layer.IsVisible || vm.IsEditorOpen || vm.IsEditorClosing);
                }
                Assert.True(vm.IsAll);
                Assert.Equal(0, backend.Calls);
            }
            finally { window.Close(); }

            byte[] RightSide()
            {
                using var bitmap = window.CaptureRenderedFrame();
                Assert.NotNull(bitmap);
                using var pixels = bitmap.Lock();
                // Compare the right half of the middle row against the underlying page.
                var row = new byte[pixels.RowBytes / 2];
                var start = pixels.Address + pixels.Size.Height / 2 * pixels.RowBytes + row.Length;
                System.Runtime.InteropServices.Marshal.Copy(start, row, 0, row.Length);
                return row;
            }
        });

    [Theory]
    [InlineData(1200, "zh-Hans", 1.25)]
    [InlineData(720, "ar", 1.5)]
    [InlineData(420, "en", 2)]
    public Task Schedule_sheet_consumes_only_complete_background_clicks(int width, string language, double scale) => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        using var vm = new MainViewModel(services, new Updater(services.Log));
        vm.SelectedLanguage = UiText.Preference(language);
        var window = new MainWindow { Width = width, Height = 620, DataContext = vm };
        window.Show();
        window.SetRenderScaling(scale);
        try
        {
            Flush(window);
            Press(window, PhysicalKey.N, RawInputModifiers.Control);
            var inside = window.EditorSheet.TranslatePoint(new Point(6, 140), window)!.Value;
            var outside = width == 1200 ? Centre(window, window.SideNavigation.NavSettings) :
                new Point(window.ClientSize.Width - 4, 140);
            ClickPoint(inside, inside);
            Assert.True(vm.IsEditorOpen);
            ClickPoint(inside, outside);
            Assert.True(vm.IsEditorOpen);
            ClickPoint(outside, inside);
            Assert.True(vm.IsEditorOpen);
            ClickPoint(outside, outside);
            Assert.False(vm.IsEditorOpen);
            Assert.False(vm.IsDialogOpen);
            Assert.False(window.ModalLayer.IsVisible);
            Assert.True(vm.IsAll);
            if (width == 420)
            {
                Click(window, window.MenuButton);
                Assert.True(window.CompactMenu.IsVisible);
                Click(window, window.ThemeButton);
                Assert.False(window.CompactMenu.IsVisible);
                Assert.False(window.ThemeButton.Flyout!.IsOpen);
            }
            Assert.Equal(0, backend.Calls);
        }
        finally { window.Close(); }

        void ClickPoint(Point down, Point up)
        {
            window.MouseMove(down);
            window.MouseDown(down, MouseButton.Left);
            window.MouseMove(up, RawInputModifiers.LeftMouseButton);
            window.MouseUp(up, MouseButton.Left);
            Flush(window);
        }
    });

    [Theory]
    [InlineData("background")]
    [InlineData("close")]
    [InlineData("cancel")]
    [InlineData("escape")]
    [InlineData("window")]
    public Task Schedule_dismissal_checks_changes_and_can_return_to_the_same_draft(string exit) => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        UiText.SetLanguage("zh-Hans");
        var plan = new Schedule { Name = "每日重启", Action = PowerAction.Restart, Time = new(10, 25) };
        Assert.Empty(services.Schedules.Save(plan));
        using var vm = new MainViewModel(services, new Updater(services.Log));
        var window = new MainWindow { Width = 1200, Height = 800, DataContext = vm };
        window.Show();
        try
        {
            Flush(window);
            vm.EditCommand.Execute(Assert.Single(vm.Rows));
            Flush(window);
            window.Editor.ScheduleName.Text = "工作日重启";
            Exit();
            Assert.True(vm.IsEditorOpen && vm.Dialog?.IsDiscardEditor == true);
            Assert.True(window.DismissDialog.IsFocused);
            Assert.Equal(UiText.Get("KeepEditing"), window.DismissDialog.Content);
            Assert.Equal(UiText.Get("DiscardChanges"), window.ConfirmDialog.Content);
            if (exit == "background") Capture(window, "schedule-unsaved", 1.25);
            // An open reminder owns pointer and keyboard input, including save shortcuts.
            Click(window, window.SideNavigation.NavSettings);
            Press(window, PhysicalKey.S, RawInputModifiers.Control);
            Assert.True(vm.IsDialogOpen);
            Assert.True(vm.IsAll);
            Press(window, PhysicalKey.Escape);
            Assert.True(vm.IsEditorOpen && !vm.IsDialogOpen);
            Assert.Equal("工作日重启", window.Editor.ScheduleName.Text);
            Exit();
            Click(window, window.DismissDialog);
            Assert.True(vm.IsEditorOpen && !vm.IsDialogOpen);
            Assert.Equal("工作日重启", vm.Name);
            Exit();
            Click(window, window.ConfirmDialog);
            Assert.False(vm.IsEditorOpen || vm.IsDialogOpen);
            Assert.Equal(exit != "window", window.IsVisible);
            Assert.Equal("每日重启", Assert.Single(services.Schedules.All()).Name);
            Assert.Equal(1, backend.Calls);
        }
        finally { if (window.IsVisible) window.Close(); }

        void Exit()
        {
            switch (exit)
            {
                case "background": Click(window, window.SideNavigation.NavSettings); break;
                case "close": Click(window, window.Editor.CloseEditor); break;
                case "cancel": Click(window, window.Editor.CancelEditor); break;
                case "escape": Press(window, PhysicalKey.Escape); break;
                case "window": window.Close(); Flush(window); break;
            }
        }
    });

    [Fact]
    public Task Draft_comparison_tracks_real_changes_not_clock_language_or_reverted_values() => session.Run(folder =>
    {
        var (services, time, backend, _) = Fixture(folder);
        using var vm = new MainViewModel(services, new Updater(services.Log));
        vm.NewScheduleCommand.Execute(ActionStyle.Of(PowerAction.Wake));
        time.Elapsed = TimeSpan.FromMinutes(3);
        vm.SelectedLanguage = UiText.Preference("en");
        Assert.False(vm.HasEditorChanges);
        var start = vm.Time;
        Check(() => vm.Time = null, () => vm.Time = start);
        Check(() => vm.Name = "Draft", () => vm.Name = "");
        Check(() => vm.IsActive = false, () => vm.IsActive = true);
        Check(() => vm.PickDaysCommand.Execute("none"), () => vm.PickDaysCommand.Execute("weekdays"));
        Check(() => vm.InCommand.Execute("15"), () => { vm.Time = start; vm.IsOnce = false; });
        Check(() => vm.SelectedAction = ActionStyle.Of(PowerAction.Shutdown),
            () => vm.SelectedAction = ActionStyle.Of(PowerAction.Wake));
        Check(() => vm.BoundPreset = Guid.NewGuid(), () => vm.BoundPreset = null);
        vm.CancelEditCommand.Execute(null);
        Assert.False(vm.IsEditorOpen || vm.IsDialogOpen);
        Assert.Equal(0, backend.Calls);

        void Check(Action edit, Action revert)
        {
            edit();
            vm.CancelEditCommand.Execute(null);
            Assert.True(vm.Dialog?.IsDiscardEditor);
            vm.CloseDialogCommand.Execute(null);
            revert();
            Assert.False(vm.HasEditorChanges);
        }
    });

    [Fact]
    public Task Unsaved_date_and_partial_time_are_preserved_when_continuing_to_edit() => session.Run(folder =>
    {
        var (services, time, backend, _) = Fixture(folder);
        var day = time.GetLocalNow().Date.AddDays(3);
        var plan = new Schedule
        {
            Name = "Date", Action = PowerAction.Sleep, Time = new(9, 10),
            Recurrence = Recurrence.Once(DateOnly.FromDateTime(day)),
        };
        Assert.Empty(services.Schedules.Save(plan));
        using var vm = new MainViewModel(services, new Updater(services.Log));
        var window = new MainWindow { DataContext = vm };
        window.Show();
        try
        {
            Flush(window);
            vm.EditCommand.Execute(Assert.Single(vm.Rows));
            Flush(window);
            var date = window.Editor.DatePicker.GetVisualDescendants().OfType<TextBox>().First();
            var original = date.Text;
            date.Focus();
            date.Text = "xx";
            Press(window, PhysicalKey.Escape);
            Assert.True(vm.Dialog?.IsDiscardEditor);
            Click(window, window.DismissDialog);
            Assert.Equal("xx", date.Text);
            Assert.Null(vm.Date);
            Press(window, PhysicalKey.S, RawInputModifiers.Control);
            Assert.Equal(UiText.Get("PickDate"), vm.Error);
            date.Focus();
            date.Text = original;
            window.Editor.TimeField.HoursBox.Focus();
            Flush(window);
            Assert.False(vm.HasEditorChanges);
            window.Editor.TimeField.HoursBox.Text = "24";
            Click(window, window.Editor.CancelEditor);
            Assert.True(vm.Dialog?.IsDiscardEditor);
            Click(window, window.CloseDialogButton);
            Assert.Equal("24", window.Editor.TimeField.HoursBox.Text);
            window.Editor.TimeField.HoursBox.Text = "09";
            Press(window, PhysicalKey.Escape);
            Assert.False(vm.IsEditorOpen || vm.IsDialogOpen);
            Assert.Equal(1, backend.Calls);
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task Closing_sheet_keeps_the_draft_until_the_transition_finishes_and_ignores_repeat_actions() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        using var vm = new MainViewModel(services, new Updater(services.Log));
        vm.NewScheduleCommand.Execute(ActionStyle.Of(PowerAction.Sleep));
        vm.Name = "Draft";
        Action? finish = null;
        vm.AnimateEditorClose = complete => finish = complete;
        var exits = 0;
        vm.RequestExitEditor(() => exits++);
        vm.ConfirmCommand.Execute(null);
        Assert.True(vm.IsEditorClosing);
        Assert.Equal("Draft", vm.Name);
        vm.CancelEditCommand.Execute(null);
        vm.SaveCommand.Execute(null);
        Assert.False(vm.IsDialogOpen);
        Assert.Equal(0, exits);
        Assert.NotNull(finish);
        finish();
        Assert.False(vm.IsEditorClosing || vm.IsEditorOpen);
        Assert.Equal(1, exits);
        Assert.Equal(0, backend.Calls);
    });
}
