using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Markup.Xaml.Styling;
using Avalonia.VisualTree;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Fact]
    public Task Interaction_styles_run_with_and_without_motion() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var uri = new Uri("avares://TentTimer/Design/Motion.axaml");
        var motion = new StyleInclude(uri) { Source = uri };
        var styles = Application.Current!.Styles;
        Assert.DoesNotContain(styles.OfType<StyleInclude>(), sheet => sheet.Source == uri);
        styles.Add(motion);
        var window = new MainWindow { Width = 1100, Height = 788 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        try
        {
            window.DataContext = vm;
            window.Show();
            var sidebar = Get<Sidebar>(window, "SideNavigation");
            var newButton = Get<Button>(sidebar, "NewButton");
            var editor = Get<ScheduleEditor>(window, "Editor");
            var frame = window.GetVisualDescendants().OfType<Border>().Single(b => b.Classes.Contains("sheet"));
            void Render()
            {
                Flush(window);
                AvaloniaHeadlessPlatform.ForceRenderTimerTick(1);
            }

            Render();
            var point = Centre(window, newButton);
            window.MouseMove(point);
            Render();
            Assert.True(newButton.IsPointerOver);
            window.MouseDown(point, MouseButton.Left);
            Render();
            Assert.True(newButton.IsPressed);
            window.MouseUp(point, MouseButton.Left);
            Render();
            Assert.True(vm.IsEditorOpen && frame.IsVisible);
            vm.AtCommand.Execute("07:00");
            vm.PickDaysCommand.Execute("weekdays");
            Get<TextBox>(editor, "ScheduleName").Text = "晨间唤醒";
            Render();
            Press(window, PhysicalKey.Escape);
            Assert.True(vm.Dialog?.IsDiscardEditor);
            Click(window, window.ConfirmDialog);
            Assert.False(vm.IsEditorOpen);
            Click(window, Get<Button>(window, "ThemeButton"));
            Render();
            Click(window, Get<Button>(Get<ThemeOptions>(window, "ThemeMenu"), "DarkButton"));
            Render();
            Assert.Equal(ThemeChoice.Dark, vm.SelectedTheme);
            Click(window, Get<Button>(sidebar, "NavSettings"));
            Render();
            Assert.True(vm.IsSettings);
            Click(window, Get<Button>(window, "WakeBadge"));
            Render();
            Assert.True(vm.IsDialogOpen);
            Assert.Equal(0, backend.Calls);
        }
        finally
        {
            window.Close();
            styles.Remove(motion);
        }
    });
}
