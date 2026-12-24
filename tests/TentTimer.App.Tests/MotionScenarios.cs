using Avalonia;
using Avalonia.Animation;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Markup.Xaml.Styling;
using Avalonia.VisualTree;
using TentTimer.App.Design;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Theory]
    [InlineData("Light")]
    [InlineData("Dark")]
    [InlineData("Space")]
    public Task Sidebar_selection_fades_without_recoloring_the_pill(string theme) => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        services.Settings = services.Settings with { Theme = theme, SpaceUnlocked = true };
        using var vm = ThemeModel(services);
        var styles = Application.Current!.Styles;
        var motion = Motion.Styles();
        var window = new MainWindow { Width = 1100, Height = 740, DataContext = vm };
        try
        {
            styles.Add(motion);
            window.Show();
            Flush(window);
            var sidebar = window.SideNavigation;
            var outgoing = SelectionSurface(sidebar.NavAll);
            var incoming = SelectionSurface(sidebar.NavUpcoming);
            var history = SelectionSurface(sidebar.NavPast);
            Assert.Equal(theme == "Space", window.Classes.Contains("space"));
            var fill = outgoing.Background;
            Assert.NotNull(fill);

            // A transparent-white intermediate brush flashes even when both endpoints look right.
            Assert.Contains(outgoing.Transitions!, t => t is DoubleTransition);
            var levels = new List<double> { outgoing.Opacity };
            bool changedFill = false;
            outgoing.PropertyChanged += (_, change) =>
            {
                if (change.Property == Visual.OpacityProperty) levels.Add(outgoing.Opacity);
                if (change.Property == Border.BackgroundProperty) changedFill = true;
            };
            Click(window, sidebar.NavUpcoming);
            Assert.True(vm.IsUpcomingPage);
            PumpUntil(() => outgoing.Opacity == 0 && incoming.Opacity == 1);
            Assert.Equal(1, levels[0]);
            Assert.Equal(0, levels[^1]);
            Assert.Equal(levels.OrderDescending(), levels);

            Click(window, sidebar.NavPast);
            Click(window, sidebar.NavAll);
            PumpUntil(() => outgoing.Opacity == 1 && incoming.Opacity == 0 && history.Opacity == 0);
            Assert.True(vm.IsAll);
            Assert.False(changedFill);
            Assert.Same(fill, outgoing.Background);
            Assert.Equal(0, backend.Calls);
        }
        finally
        {
            window.Close();
            styles.Remove(motion);
        }
    });

    [Theory]
    [InlineData(780, "Light")]
    [InlineData(420, "Space")]
    public Task Sidebar_selection_updates_immediately_in_reduced_motion(int width, string theme) => session.Run(folder =>
    {
        var (services, _, _, _) = Fixture(folder);
        services.Settings = services.Settings with { Theme = theme, SpaceUnlocked = true };
        using var vm = ThemeModel(services);
        var window = new MainWindow { Width = width, Height = 620, DataContext = vm };
        try
        {
            window.Show();
            Flush(window);
            var popup = window.MenuButton.IsEffectivelyVisible;
            if (popup) Click(window, window.MenuButton);
            var sidebar = popup ? window.CompactNav : window.SideNavigation;
            Assert.Equal(1, SelectionSurface(sidebar.NavAll).Opacity);
            Assert.Equal(0, SelectionSurface(sidebar.NavUpcoming).Opacity);
            Click(window, sidebar.NavUpcoming);
            Assert.True(vm.IsUpcomingPage);
            if (popup) Click(window, window.MenuButton);
            Assert.Equal(0, SelectionSurface(sidebar.NavAll).Opacity);
            Assert.Equal(1, SelectionSurface(sidebar.NavUpcoming).Opacity);
        }
        finally { window.Close(); }
    });

    static Border SelectionSurface(Button button) => button.GetVisualDescendants().OfType<Border>()
        .Single(border => border.Name == "ButtonSurface");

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
