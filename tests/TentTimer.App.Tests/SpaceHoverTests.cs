using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Media;
using Avalonia.VisualTree;
using TentTimer.App.Design;
using TentTimer.App.Views;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Theory]
    [InlineData(1d)]
    [InlineData(1.25d)]
    [InlineData(1.5d)]
    public Task Space_hover_follows_the_current_row_in_the_same_input_turn(double scale) => session.Run(folder =>
    {
        var (services, _, _, _) = Fixture(folder);
        using var vm = ThemeModel(services);
        vm.NavigateCommand.Execute("About");
        Assert.True(vm.UnlockSpace());
        vm.ChooseThemeCommand.Execute("Space");
        var styles = Application.Current!.Styles;
        var motion = Motion.Styles();
        var previous = Environment.GetEnvironmentVariable("TENTTIMER_REDUCED_MOTION");
        var w = new MainWindow { Width = 1200, Height = 800, DataContext = vm };
        w.SetRenderScaling(scale);
        try
        {
            Environment.SetEnvironmentVariable("TENTTIMER_REDUCED_MOTION", null);
            if (Motion.IsEnabled) styles.Add(motion);
            w.Show();
            Flush(w);
            if (vm.IsDialogOpen) Click(w, w.ConfirmDialog);
            vm.NavigateCommand.Execute("About");
            Flush(w);
            var guide = w.InfoPage.GuideRow;
            var scroll = guide.FindAncestorOfType<ScrollViewer>()!;
            scroll.Offset = new Vector(0, 112);
            w.MouseMove(new Point(2, 2));
            Flush(w);
            var topics = guide.GetVisualDescendants().OfType<Button>().Where(b => b.Classes.Contains("menu")).ToList();
            var nav = w.SideNavigation.GetVisualDescendants().OfType<Button>()
                .Where(b => b.IsEffectivelyVisible && b.Classes.Contains("nav") && !b.Classes.Contains("selected")).ToList();
            Assert.Equal(8, topics.Count);
            Assert.Contains(Get<Button>(w.SideNavigation, "NavSettings"), nav);
            static Border Part(Button b, string name) =>
                b.GetVisualDescendants().OfType<Border>().First(p => p.Name == name);
            var targets = topics.Concat(nav).Select(b =>
                (Button: b, Point: Centre(w, b), Glow: Part(b, b.Classes.Contains("nav") ? "StateLayer" : "ButtonSurface"),
                 State: Part(b, "StateLayer"))).ToArray();

            // No frame clock or UI pump between moves. A delayed shadow can otherwise
            // light an earlier target long after the pointer has reached the next one.
            foreach (var current in targets.Concat(targets.Reverse()))
            {
                w.MouseMove(current.Point);
                Assert.True(current.Button.IsPointerOver, current.Button.Name);
                foreach (var row in targets)
                {
                    var over = row.Button == current.Button;
                    Assert.Equal(over, row.Glow.BoxShadow.Count > 0);
                    Assert.Equal(over, row.State.Background is ISolidColorBrush { Color.A: > 0 });
                }
            }
            if (scale == 1.25) SpaceFrame(w, "hover-about");
            w.MouseMove(new Point(2, 2));
            Assert.All(targets, row => Assert.Equal(0, row.Glow.BoxShadow.Count));
            Assert.True(vm.IsAbout);
            if (scale == 1.25)
            {
                w.MouseMove(Centre(w, Get<Button>(w.SideNavigation, "NavSettings")));
                SpaceFrame(w, "hover-nav");
            }

            var first = targets[0];
            w.MouseMove(first.Point);
            var hover = first.State.Background;
            w.MouseDown(first.Point, MouseButton.Left);
            Assert.NotEqual(hover, first.State.Background);
            w.MouseUp(first.Point, MouseButton.Left);
            Assert.Equal(hover, first.State.Background);
            Assert.Contains("selected", first.Button.Classes);
            Click(w, first.Button);
            Assert.DoesNotContain("selected", first.Button.Classes);

            // Switching away restores the regular theme, including its own state animation.
            vm.ChooseThemeCommand.Execute("Dark");
            Flush(w);
            Assert.DoesNotContain("spaceMotion", w.Classes);
            w.MouseMove(first.Point);
            Assert.Equal(0, first.Glow.BoxShadow.Count);
            if (Motion.IsEnabled) Assert.NotNull(first.State.Transitions);
        }
        finally
        {
            w.Close();
            styles.Remove(motion);
            Environment.SetEnvironmentVariable("TENTTIMER_REDUCED_MOTION", previous);
        }
    });
}
