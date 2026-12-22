using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.VisualTree;
using TentTimer.App.Space;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    static readonly PhysicalKey[] Combination =
    [
        PhysicalKey.ArrowUp, PhysicalKey.ArrowUp, PhysicalKey.ArrowDown, PhysicalKey.ArrowDown,
        PhysicalKey.ArrowLeft, PhysicalKey.ArrowRight, PhysicalKey.ArrowLeft, PhysicalKey.ArrowRight,
        PhysicalKey.B, PhysicalKey.A, PhysicalKey.Enter
    ];

    [Fact]
    public void Space_code_ignores_auto_repeat_and_never_completes_on_a_wrong_or_expired_prefix()
    {
        var keys = new SpaceSequence();
        var now = TimeSpan.Zero;
        foreach (var wrongAt in Enumerable.Range(0, 11))
        {
            for (int i = 0; i < wrongAt; ++i)
            {
                var k = SpaceSequence.Code[i];
                Assert.Equal(SequenceResult.Accepted, keys.Press(k, KeyModifiers.None, now));
                Assert.Equal(SequenceResult.Repeated, keys.Press(k, KeyModifiers.None, now));
                keys.Release(k);
            }
            Assert.Equal(wrongAt == 0 ? SequenceResult.Ignore : SequenceResult.Mistake, keys.Press(Key.Z, 0, now));
            Assert.Equal(0, keys.Count);
        }
        Assert.Equal(SequenceResult.Accepted, keys.Press(Key.Up, 0, now));
        Assert.False(keys.Expire(now += TimeSpan.FromMilliseconds(2999)));
        Assert.True(keys.Expire(now += TimeSpan.FromMilliseconds(2)));
        Assert.Equal(SequenceResult.Repeated, keys.Press(Key.Up, 0, now));
        Assert.Equal(0, keys.Count);
        keys.Release(Key.Up);
        Assert.Equal(SequenceResult.Ignore, keys.Press(Key.Up, KeyModifiers.Control, now));
        keys.Reset();
        for (var i = 0; i < Combination.Length; i++)
        {
            var k = SpaceSequence.Code[i];
            Assert.Equal(i == 10 ? SequenceResult.Confirmed : SequenceResult.Accepted,
                keys.Press(k, k is Key.A or Key.B ? KeyModifiers.Shift : 0, now += TimeSpan.FromSeconds(2)));
            keys.Release(k);
        }
        Assert.Equal(0, keys.Count);
    }

    [Fact]
    public Task Space_input_is_scoped_to_the_active_about_page_and_clears_on_lost_context() =>
        session.Run(folder =>
        {
            var (services, time, backend, _) = Fixture(folder);
            using var vm = ThemeModel(services);
            var w = new MainWindow(false, time) { Width = 1200, Height = 800, DataContext = vm };
            w.Show();
            try
            {
                Flush(w);
                Assert.False(w.Discovery.Listening);
                Press(w, PhysicalKey.ArrowUp);
                Assert.False(w.DiscoveryHost.IsVisible);
                Click(w, Get<Button>(w.SideNavigation, "NavAbout"));
                Assert.True(vm.IsAbout);
                Assert.True(w.IsActive);
                Assert.True(w.Discovery.Listening);
                Assert.Empty(w.DiscoveryHost.Children);
                w.KeyPressQwerty(PhysicalKey.ArrowUp, RawInputModifiers.None);
                w.KeyPressQwerty(PhysicalKey.ArrowUp, RawInputModifiers.None);
                w.KeyReleaseQwerty(PhysicalKey.ArrowUp, RawInputModifiers.None);
                Flush(w);
                Assert.Equal(1, w.Discovery.Progress);
                Assert.False(w.DiscoveryHost.IsHitTestVisible);
                Press(w, PhysicalKey.ArrowDown);
                Assert.Equal(0, w.Discovery.Progress);
                Assert.False(w.DiscoveryHost.IsVisible);
                Press(w, PhysicalKey.ArrowUp);
                time.Elapsed += TimeSpan.FromMilliseconds(3010);
                w.Discovery.UpdateFrame();
                Assert.False(w.Discovery.Ticking);
                Assert.Equal(0, w.Discovery.Progress);
                Press(w, PhysicalKey.ArrowUp);
                vm.NavigateCommand.Execute("Settings");
                Flush(w);
                Assert.Equal(0, w.Discovery.Progress);
                Assert.False(w.Discovery.Listening);
                Click(w, Get<Button>(w.SideNavigation, "NavAbout"));
                Press(w, PhysicalKey.ArrowUp);
                w.Hide();
                Flush(w);
                Assert.False(w.Discovery.Listening);
                Assert.Equal(0, w.Discovery.Progress);
                w.Show();
                Flush(w);
                Assert.True(w.Discovery.Listening);
                var search = w.InfoPage.GetVisualDescendants().OfType<TextBox>().First(t => t.IsEffectivelyVisible);
                search.Focus();
                Press(w, PhysicalKey.ArrowUp);
                Assert.Equal(0, w.Discovery.Progress);
                Assert.False(vm.IsSpaceUnlocked);
                Assert.Equal(0, backend.Calls);
            }
            finally { w.Close(); }
        });

    [Fact]
    public Task Space_reduced_motion_confirmation_does_not_choose_for_me_and_can_be_replayed() => session.Run(folder =>
    {
        var (services, time, backend, _) = Fixture(folder);
        using var vm = ThemeModel(services);
        var w = new MainWindow(false, time) { Width = 1200, Height = 800, DataContext = vm };
        w.Show();
        try
        {
            Click(w, Get<Button>(w.SideNavigation, "NavAbout"));
            foreach (var key in Combination[..^1]) Press(w, key);
            Assert.Equal(10, w.Discovery.Progress);
            Assert.False(vm.IsSpaceUnlocked);
            w.KeyPressQwerty(PhysicalKey.Enter, RawInputModifiers.None);
            Flush(w);
            Assert.True(vm.IsSpaceUnlocked);
            Assert.True(w.SceneGuard.Guarded);
            Assert.False(w.Discovery.Ticking);
            w.KeyPressQwerty(PhysicalKey.Enter, RawInputModifiers.None);
            w.KeyReleaseQwerty(PhysicalKey.Enter, RawInputModifiers.None);
            Flush(w);
            Assert.True(w.Discovery.Showing);
            Assert.True(vm.IsLightTheme);
            var invitation = Assert.Single(w.DiscoveryHost.Children.OfType<SpaceInvitation>());
            Assert.True(invitation.Universe.HasResources);
            Assert.False(invitation.Universe.IsTicking);
            var previous = Centre(w, invitation.Headline);
            w.Width = 640;
            w.Height = 590;
            Flush(w);
            Assert.NotEqual(previous, Centre(w, invitation.Headline));
            Assert.InRange(Math.Abs(Centre(w, invitation.Headline).X - w.Bounds.Width / 2), 0, 2);
            Click(w, invitation.UseLater);
            Assert.False(w.SceneGuard.Guarded);
            Assert.False(w.Discovery.Showing);
            Assert.True(vm.IsLightTheme);
            var stored = AppSettings.Load(Path.Combine(services.DataDirectory, "settings.json"));
            Assert.True(stored.SpaceUnlocked);
            Assert.Equal("Light", stored.Theme);
            foreach (var key in Combination) Press(w, key);
            invitation = Assert.Single(w.DiscoveryHost.Children.OfType<SpaceInvitation>());
            Click(w, invitation.EnableSpace);
            Assert.True(vm.IsSpaceTheme);
            Assert.True(w.StarField.HasResources);
            Assert.False(w.StarField.IsTicking);
            Assert.Contains("space", w.Classes);
            Assert.DoesNotContain("spaceMotion", w.Classes);
            Assert.Equal(0, backend.Calls);
            vm.ChooseThemeCommand.Execute("System");
            Flush(w);
            Assert.False(w.StarField.HasResources);
            Assert.DoesNotContain("space", w.Classes);
        }
        finally { w.Close(); }
    });

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public Task Space_wrong_input_keeps_the_about_page_and_accepts_an_immediate_retry(bool animated) =>
        session.Run(folder =>
        {
            var (services, time, backend, _) = Fixture(folder);
            using var vm = ThemeModel(services);
            var w = new MainWindow(animated, time) { Width = 1200, Height = 800, DataContext = vm };
            w.Show();
            try
            {
                void Step(int ms)
                {
                    time.Elapsed += TimeSpan.FromMilliseconds(ms);
                    w.Discovery.UpdateFrame();
                    Flush(w);
                }

                var about = Get<Button>(w.SideNavigation, "NavAbout");
                Click(w, about);
                about.Focus();
                Press(w, PhysicalKey.ArrowUp);
                Step(50);
                if (animated)
                {
                    var tilt = Assert.IsType<Avalonia.Media.MatrixTransform>(w.Shell.RenderTransform);
                    Assert.InRange(tilt.Matrix.M32, -50.1, -49.9);
                    Assert.NotNull(w.Shell.CacheMode);
                }
                else Assert.Null(w.Shell.RenderTransform);

                Press(w, PhysicalKey.ArrowRight);
                Step(57);
                Assert.Equal(0, w.Discovery.Progress);
                if (animated)
                {
                    var shake = Assert.IsType<Avalonia.Media.MatrixTransform>(w.Shell.RenderTransform);
                    Assert.True(Math.Abs(shake.Matrix.M31) > .1);
                }
                // Even if more keys from the bad attempt arrive, Enter must not click a nav button.
                foreach (var key in Combination[2..]) Press(w, key);
                Assert.True(vm.IsAbout);
                Assert.Same(about, w.FocusManager?.GetFocusedElement());
                Assert.False(vm.IsSpaceUnlocked);

                foreach (var key in Combination)
                {
                    Press(w, key);
                    Step(50);
                    if (!animated || key == PhysicalKey.Enter) continue;
                    var pose = Assert.IsType<Avalonia.Media.MatrixTransform>(w.Shell.RenderTransform).Matrix;
                    switch (key)
                    {
                        case PhysicalKey.ArrowDown: Assert.True(pose.M32 > 0); break;
                        case PhysicalKey.ArrowLeft: Assert.True(pose.M31 < 0); break;
                        case PhysicalKey.ArrowRight: Assert.True(pose.M31 > 0); break;
                        case PhysicalKey.A:
                        case PhysicalKey.B:
                            Assert.InRange(pose.M11, .699, .701);
                            Assert.InRange(pose.M22, .699, .701);
                            break;
                    }
                }
                Step(2150);
                Assert.True(vm.IsSpaceUnlocked);
                Assert.True(w.Discovery.Showing);
                Assert.Equal(0d, w.SceneGuard.Opacity);
                Press(w, PhysicalKey.Escape);
                Step(345);
                Assert.False(w.Discovery.Showing);
                Assert.Equal(1d, w.SceneGuard.Opacity);
                Assert.Null(w.Shell.RenderTransform);
                Assert.Null(w.Shell.CacheMode);
                Assert.Same(about, w.FocusManager?.GetFocusedElement());

                // A genuine pause should not start another three seconds of suppressed input.
                int clicks = 0;
                about.Click += (_, _) => clicks++;
                Press(w, PhysicalKey.ArrowUp);
                Step(3001);
                Assert.Equal(0, w.Discovery.Progress);
                Press(w, PhysicalKey.Enter);
                Assert.Equal(1, clicks);
                Assert.Equal(0, backend.Calls);
            }
            finally { w.Close(); }
        });
}
