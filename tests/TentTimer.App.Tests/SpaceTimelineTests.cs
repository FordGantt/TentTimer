using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Media.Imaging;
using TentTimer.App.Design;
using TentTimer.App.Space;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    // Capture the compositor output (including DPI transforms), not a recreation of the scene.
    static void SpaceFrame(Window window, string name)
    {
        Flush(window);
        if (Environment.GetEnvironmentVariable("TENTTIMER_TEST_ARTIFACTS") is not { Length: > 0 } folder) return;
        using var frame = window.CaptureRenderedFrame();
        Assert.NotNull(frame);
        var path = Path.Combine(folder, name + ".png");
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        frame.Save(path, PngBitmapEncoderOptions.Default);
    }

    [Theory]
    [InlineData(1200, 800, 1d)]
    [InlineData(420, 480, 1.5d)]
    [InlineData(920, 660, 1.25d)]
    public Task Space_animated_discovery_moves_only_the_page_until_confirmed_and_blocks_during_unlock(
        int width, int height, double scale) => session.Run(folder =>
    {
        var (services, time, backend, _) = Fixture(folder);
        using var vm = ThemeModel(services);
        var w = new MainWindow(true, time) { Width = width, Height = height, DataContext = vm };
        w.SetRenderScaling(scale);
        string? previous = Environment.GetEnvironmentVariable("TENTTIMER_REDUCED_MOTION");
        try
        {
            // The desktop fixture normally forces static backgrounds. Exercise the real
            // window policy here, including a host with system animations disabled.
            Environment.SetEnvironmentVariable("TENTTIMER_REDUCED_MOTION", null);
            bool cacheSky = Motion.IsEnabled;
            w.Show();

            void Step(int ms, string? shot = null)
            {
                time.Elapsed += TimeSpan.FromMilliseconds(ms);
                w.Discovery.UpdateFrame();
                Flush(w);
                if (shot != null) SpaceFrame(w, $"space-{width}-{shot}");
            }

            vm.NavigateCommand.Execute("About");
            w.Focus();
            Step(0);
            Assert.True(w.Discovery.Listening);
            Assert.False(w.DiscoveryHost.IsVisible);
            Press(w, PhysicalKey.ArrowUp);
            Step(50, "first");
            Assert.Empty(w.DiscoveryHost.Children);
            Assert.False(w.DiscoveryHost.IsVisible);
            Press(w, PhysicalKey.ArrowUp);
            Step(220);
            Press(w, PhysicalKey.ArrowRight);
            Assert.Equal(0, w.Discovery.Progress);
            Step(75, "miss");
            Step(300);
            Assert.False(w.DiscoveryHost.IsVisible);
            Assert.False(w.Discovery.Ticking);

            Press(w, PhysicalKey.ArrowUp);
            Step(3005);
            Assert.Equal(0, w.Discovery.Progress);
            Assert.False(w.Discovery.Ticking);
            Assert.False(w.DiscoveryHost.IsVisible);
            Assert.Null(w.Shell.RenderTransform);
            Assert.Null(w.Shell.CacheMode);

            int i = 0;
            foreach (var key in Combination[..^1])
            {
                Press(w, key, key is PhysicalKey.B or PhysicalKey.A ? RawInputModifiers.Shift : 0);
                Step(50, key switch
                {
                    PhysicalKey.B => "compress",
                    PhysicalKey.ArrowDown when i == 2 => "down",
                    PhysicalKey.ArrowLeft when i == 4 => "left",
                    PhysicalKey.ArrowRight when i == 5 => "right",
                    _ => null
                });
                Assert.Empty(w.DiscoveryHost.Children);
                Assert.Equal(++i, w.Discovery.Progress);
                Step(151);
                Assert.Null(w.Shell.RenderTransform);
            }
            Step(70, "rest");
            Assert.False(vm.IsSpaceUnlocked);
            Press(w, PhysicalKey.Enter);
            Step(40, "turn");
            var transform = Assert.IsType<Avalonia.Media.MatrixTransform>(w.Shell.RenderTransform);
            Assert.True(transform.Matrix.M12 > .7);
            Assert.True(vm.IsSpaceUnlocked);
            Assert.True(w.Discovery.Showing);
            Assert.True(w.SceneGuard.Guarded);
            Assert.False(w.Scene.IsEffectivelyEnabled && w.SceneGuard.IsHitTestVisible);
            Step(60, "swing");
            Assert.True(transform.Matrix.M12 < -.7);
            Step(115);
            Assert.Null(w.Shell.RenderTransform);
            Step(230, "stars");
            Step(390, "menu");

            var screen = Assert.Single(w.DiscoveryHost.Children.OfType<SpaceInvitation>());
            Assert.InRange(Math.Abs(Centre(w, screen.Headline).X - w.Bounds.Width / 2), 0, 2);
            Assert.True(screen.Universe.HasResources);
            Assert.InRange(screen.Universe.Child!.Bounds.Height, 80, 215);
            Assert.False(w.Discovery.Ticking);
            Assert.Null(w.Shell.CacheMode);
            Assert.False(w.StarField.IsTicking);
            w.WindowState = WindowState.Minimized;
            Flush(w);
            Assert.False(screen.Universe.IsTicking);
            Assert.False(screen.Universe.HasResources);
            w.WindowState = WindowState.Normal;
            Flush(w);
            Assert.Same(screen, Assert.Single(w.DiscoveryHost.Children));
            Assert.True(screen.Universe.HasResources);
            var point = Centre(w, screen.EnableSpace);
            Assert.True(point.Y < w.Bounds.Height - 3);
            Assert.True(Centre(w, screen.UseLater).X > point.X);
            Press(w, PhysicalKey.N, RawInputModifiers.Control);
            Assert.False(vm.IsEditorOpen);
            Click(w, screen.EnableSpace);
            Step(0);
            Assert.Equal(1d, screen.Opacity);
            Step(165);
            Assert.True(w.SceneGuard.Guarded);
            Step(188);
            Assert.True(vm.IsSpaceTheme);
            Assert.False(w.Discovery.Ticking);
            Assert.Empty(w.DiscoveryHost.Children);
            Assert.False(w.SceneGuard.Guarded);
            Assert.False(screen.Universe.IsTicking);
            Assert.False(screen.Universe.HasResources);
            Assert.Equal(0, backend.Calls);
            Assert.True(w.StarField.HasResources);
            Assert.Equal(cacheSky, w.Shell.CacheMode is not null);
            Assert.Equal(cacheSky, w.StarField.IsTicking);
            w.WindowState = WindowState.Minimized;
            Flush(w);
            Assert.False(w.StarField.IsTicking);
            Assert.False(w.StarField.HasResources);
            Assert.Null(w.Shell.CacheMode);
            Assert.False(w.Discovery.Listening);
            w.WindowState = WindowState.Normal;
            Flush(w);
            Assert.True(w.StarField.HasResources);
            Assert.Equal(cacheSky, w.Shell.CacheMode is not null);
            Assert.Equal(cacheSky, w.StarField.IsTicking);
            w.Hide();
            Assert.Null(w.Shell.CacheMode);
            Assert.False(w.StarField.IsTicking);
            Assert.False(w.StarField.HasResources);
        }
        finally
        {
            Environment.SetEnvironmentVariable("TENTTIMER_REDUCED_MOTION", previous);
            w.Close();
        }
    });

    [Fact]
    public Task Space_record_the_actual_window_with_a_fixed_input_clock_when_requested() => session.Run(folder =>
    {
        bool recording = Environment.GetEnvironmentVariable("TENTTIMER_MOTION_CAPTURE") == "1" &&
            Environment.GetEnvironmentVariable("TENTTIMER_TEST_ARTIFACTS") is { Length: > 0 };
        var (services, time, backend, _) = Fixture(folder, new(false, true, true, true, true, true) { RtcFromHibernate = true });
        SpaceScheduleExamples(services);
        using var vm = ThemeModel(services);
        var styles = Application.Current!.Styles;
        var motion = Motion.Styles();
        var original = Environment.GetEnvironmentVariable("TENTTIMER_REDUCED_MOTION");
        var w = new MainWindow(true, time) { Width = 1200, Height = 800, DataContext = vm };
        try
        {
            // Same scene and real input for CI and recording. Only the latter saves every frame.
            Environment.SetEnvironmentVariable("TENTTIMER_REDUCED_MOTION", null);
            if (Motion.IsEnabled) styles.Add(motion);
            w.Show();
            Flush(w);
            if (vm.IsDialogOpen) Click(w, w.ConfirmDialog);
            Click(w, Get<Button>(w.SideNavigation, "NavAbout"));
            w.MouseMove(new Point(1, 1));
            Assert.True(vm.IsAbout);
            int index = 0;
            // The wrong key is followed by a new attempt during the shake. Intervals vary down to 167 ms.
            int[] taps = [90, 104, 122, 132, 152, 167, 181, 196, 210, 229, 248];
            for (int frame = 0; frame < 684; frame++)
            {
                time.Elapsed = TimeSpan.FromSeconds(frame / 60d);
                if (frame == 54) Press(w, PhysicalKey.ArrowUp);
                if (frame == 81) Press(w, PhysicalKey.ArrowRight);
                if (index < taps.Length && frame == taps[index])
                    Press(w, Combination[index++]);
                if (frame is > 320 and < 371)
                {
                    var menu = Assert.Single(w.DiscoveryHost.Children.OfType<SpaceInvitation>());
                    var target = Centre(w, menu.EnableSpace);
                    var frac = Math.Clamp((frame - 323) / 33d, 0, 1);
                    w.MouseMove(new Point(target.X + 100 * (1 - frac), target.Y + 100 * (1 - frac)));
                    if (frame == 365) w.MouseDown(target, MouseButton.Left);
                    if (frame == 370) w.MouseUp(target, MouseButton.Left);
                }
                if (frame is >= 429 and <= 438 or >= 533 and <= 542)
                {
                    var nav = Get<Button>(w.SideNavigation, frame < 500 ? "NavSettings" : "NavAll");
                    var target = Centre(w, nav);
                    w.MouseMove(target);
                    if (frame is 433 or 537) w.MouseDown(target, MouseButton.Left);
                    if (frame is 438 or 542) w.MouseUp(target, MouseButton.Left);
                }
                if (frame == 462) Assert.True(vm.IsSettings);
                if (frame is > 545 and < 642)
                {
                    var t = (frame - 545) / 97d;
                    w.MouseMove(new Point(100 + t * 1010, 170 + Math.Sin(Math.PI * t) * 96));
                }
                w.Discovery.UpdateFrame();
                if (recording) SpaceFrame(w, $"sequence/{frame:0000}");
                else if (frame % 12 == 0) Flush(w);
            }
            Assert.True(vm.IsSpaceTheme && vm.IsAll);
            Assert.False(w.Discovery.Ticking);
            Assert.Equal(4, backend.Calls);
        }
        finally
        {
            w.Close();
            styles.Remove(motion);
            Environment.SetEnvironmentVariable("TENTTIMER_REDUCED_MOTION", original);
        }
    });
}
