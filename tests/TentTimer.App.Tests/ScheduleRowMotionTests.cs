using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Presenters;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Media;
using Avalonia.VisualTree;
using TentTimer.App.Design;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    static ListBoxItem? PlanItem(ListBox list, EntryRow row) =>
        list.GetRealizedContainers().OfType<ListBoxItem>().SingleOrDefault(i => i.DataContext == row);

    static Button PlanSwitch(Control item) =>
        item.GetVisualDescendants().OfType<Button>().Single(b => b.Classes.Contains("switch"));

    static void AssertNoSlideSurface(Control item)
    {
        var presenter = item as ContentPresenter ?? item.GetVisualDescendants().OfType<ContentPresenter>()
            .Single(p => p.Name == "RowPresenter");
        Assert.True(presenter.Background is null or ISolidColorBrush { Color.A: 0 },
            $"Unexpected slide background: {presenter.Background}");
        Assert.Equal(0, presenter.BoxShadow.Count);
        Assert.Equal(default, presenter.CornerRadius);
    }

    static void WithPlans(string folder, string theme, double scale, int count, bool animate,
        Action<MainWindow, MainViewModel, ListBox> test)
    {
        var (services, _, _, _) = Fixture(folder);
        services.WakeGuide.Acknowledge();
        for (var i = 0; i < count; i++)
            Assert.Empty(services.Schedules.Save(new Schedule
            {
                Name = $"Plan {i:D2}", Action = i == 0 ? PowerAction.Wake : PowerAction.Shutdown,
                Time = new TimeOnly(7, 0).AddMinutes(50 * i), Recurrence = Recurrence.Daily
            }));
        if (theme == "Custom")
            ThemeStore.Commit(services, new(ThemeChoice.Light, new(),
                LayoutOperations.Hide(LayoutRegistry.Default, "upcoming.clock")));
        using var vm = ThemeModel(services);
        if (theme == "Space") { vm.NavigateCommand.Execute("About"); Assert.True(vm.UnlockSpace()); }
        if (theme != "Custom") vm.ChooseThemeCommand.Execute(theme);
        vm.NavigateCommand.Execute("Upcoming");
        var previous = Environment.GetEnvironmentVariable("TENTTIMER_REDUCED_MOTION");
        var window = new MainWindow { DataContext = vm, Width = 1060, Height = 730 };
        try
        {
            Environment.SetEnvironmentVariable("TENTTIMER_REDUCED_MOTION", animate ? null : "1");
            window.Show();
            window.SetRenderScaling(scale);
            Flush(window);
            if (vm.IsDialogOpen) Click(window, window.ConfirmDialog);
            var list = window.GetVisualDescendants().OfType<ListBox>()
                .Single(b => b.Name == "ScheduleList" && b.IsEffectivelyVisible);
            Assert.Equal(count, vm.Rows.Count);
            if (theme == "Custom") Assert.True(window.BoardScroll.IsVisible);
            test(window, vm, list);
        }
        finally
        {
            window.Close();
            Environment.SetEnvironmentVariable("TENTTIMER_REDUCED_MOTION", previous);
        }
    }

    [Theory]
    [InlineData("Light", 1.25)]
    [InlineData("Dark", 1)]
    [InlineData("Space", 1.5)]
    [InlineData("Custom", 2)]
    public Task Schedule_rows_slide_in_both_directions_with_live_hit_targets(string theme, double scale) =>
        session.Run(folder => WithPlans(folder, theme, scale, 2, true, (window, vm, list) =>
        {
            var first = vm.Rows[0];
            var other = vm.Rows[1];
            var top = PlanItem(list, first)!.TranslatePoint(default, list)!.Value.Y;
            var bottom = PlanItem(list, other)!.TranslatePoint(default, list)!.Value.Y;
            foreach (var pause in new[] { true, false })
            {
                var samples = new List<(double Y, bool Hit, string Target)>();
                bool trace = true;
                void Measure(TimeSpan _)
                {
                    if (!trace) return;
                    if (PlanItem(list, first) is { RenderTransform: TranslateTransform } item)
                    {
                        var button = PlanSwitch(item);
                        var point = Centre(window, button);
                        var hit = window.InputHitTest(point) as Visual;
                        samples.Add((item.TranslatePoint(default, list)!.Value.Y,
                            hit == button || hit?.FindAncestorOfType<Button>() == button,
                            $"{hit?.GetType().Name}, {((hit as Control)?.DataContext as EntryRow)?.Name}, " +
                            $"{(hit?.FindAncestorOfType<Button>()?.CommandParameter as EntryRow)?.Name}, {hit?.IsAttachedToVisualTree()}"));
                    }
                    window.RequestAnimationFrame(Measure);
                }
                window.RequestAnimationFrame(Measure);
                Click(window, PlanSwitch(PlanItem(list, first)!));
                Assert.Equal(pause, first.IsPaused);
                Assert.Same(first, vm.Rows[pause ? 1 : 0]);
                PumpUntil(() => PlanItem(list, first)?.RenderTransform is not TranslateTransform);
                trace = false;
                if (Motion.IsEnabled)
                {
                    Assert.Contains(samples, s => s.Y > top + 2 && s.Y < bottom - 2);
                    Assert.All(samples, s => Assert.True(s.Hit, $"Incorrect hit target at {s.Y} -> {s.Target}"));
                    Assert.True(samples.Zip(samples.Skip(1),
                        (a, b) => pause ? b.Y >= a.Y - .1 : b.Y <= a.Y + .1).All(b => b));
                }
                var finished = PlanItem(list, first)!;
                Assert.Equal(pause ? bottom : top, finished.TranslatePoint(default, list)!.Value.Y, 1);
                Assert.Equal(0, finished.ZIndex);
                Assert.DoesNotContain("travelling", finished.Classes);
                Assert.Null(PlanItem(list, other)!.Clip);
            }
        }));

    [Theory]
    [InlineData("Light")]
    [InlineData("Dark")]
    [InlineData("Space")]
    [InlineData("Custom")]
    public Task Schedule_slide_preserves_row_paint_and_masks_only_the_crossing_area(string theme) =>
        session.Run(folder => WithPlans(folder, theme, 1.25, 2, true, (window, vm, list) =>
        {
            if (!Motion.IsEnabled) return;
            var first = vm.Rows[0];
            var other = vm.Rows[1];
            var item = PlanItem(list, first)!;
            var row = item.GetVisualDescendants().OfType<Border>().Single(b => b.Classes.Contains("row"));
            var paint = (row.Background, row.BorderBrush, row.CornerRadius, row.BoxShadow);
            vm.ToggleCommand.Execute(first);
            window.UpdateLayout();
            AssertNoSlideSurface(item);
            Assert.Equal(paint, (row.Background, row.BorderBrush, row.CornerRadius, row.BoxShadow));
            var neighbour = PlanItem(list, other)!;
            PumpUntil(() => item.TranslatePoint(default, list)!.Value.Y > 4);
            var area = new Rect(item.TranslatePoint(default, neighbour)!.Value, item.Bounds.Size);
            var covered = area.Intersect(new Rect(neighbour.Bounds.Size));
            Assert.True(covered.Height > 0);
            Assert.NotNull(neighbour.Clip);
            Assert.False(neighbour.Clip.FillContains(covered.Center));
            if (covered.Bottom < neighbour.Bounds.Height - 1)
                Assert.True(neighbour.Clip.FillContains(new Point(20, neighbour.Bounds.Height - .5)));
            PumpUntil(() => item.RenderTransform is not TranslateTransform);
            Assert.Null(neighbour.Clip);
        }));

    [Fact]
    public Task Schedule_rows_can_reverse_mid_slide_and_stop_when_filtered() =>
        session.Run(folder => WithPlans(folder, "Light", 1.25, 2, true, (window, vm, list) =>
        {
            var first = vm.Rows[0];
            vm.ToggleCommand.Execute(first);
            window.UpdateLayout();
            Assert.True(first.IsPaused);
            if (Motion.IsEnabled)
            {
                PumpUntil(() => PlanItem(list, first)?.RenderTransform is TranslateTransform { Y: < -2 } &&
                    PlanItem(list, first)!.TranslatePoint(default, list)!.Value.Y > 3);
                var before = PlanItem(list, first)!.TranslatePoint(default, list)!.Value.Y;
                vm.ToggleCommand.Execute(first);
                window.UpdateLayout();
                Assert.Equal(before, PlanItem(list, first)!.TranslatePoint(default, list)!.Value.Y, 1);
                Assert.False(first.IsPaused);
            }
            vm.SearchText = "Plan 01";
            Flush(window);
            Assert.Single(vm.Rows);
            Assert.All(list.GetRealizedContainers(), item =>
            {
                Assert.IsNotType<TranslateTransform>(item.RenderTransform);
                Assert.Null(item.Clip);
            });
        }));

    [Fact]
    public Task Schedule_rows_leave_the_viewport_without_realizing_the_whole_list() =>
        session.Run(folder => WithPlans(folder, "Dark", 1, 14, true, (window, vm, list) =>
        {
            var first = vm.Rows[0];
            var flight = list.FindAncestorOfType<SchedulePage>()!.RowFlight;
            vm.ToggleCommand.Execute(first);
            window.UpdateLayout();
            Assert.Same(first, vm.Rows[^1]);
            Assert.Null(PlanItem(list, first));
            if (Motion.IsEnabled)
            {
                var departing = Assert.Single(flight.Children);
                Assert.Same(first, departing.DataContext);
                AssertNoSlideSurface(departing);
            }
            PumpUntil(() => flight.Children.Count == 0);
            Assert.All(list.GetRealizedContainers(), item => Assert.Null(item.Clip));
            Assert.True(list.GetRealizedContainers().Count() < vm.Rows.Count);
            Assert.Equal(0, list.GetVisualDescendants().OfType<ScrollViewer>().First().Offset.Y);
        }));

    [Fact]
    public Task Schedule_rows_preserve_the_switch_and_order_when_multiple_neighbours_move() =>
        session.Run(folder => WithPlans(folder, "Light", 1, 6, true, (window, vm, list) =>
        {
            var original = vm.Rows.ToArray();
            var first = original[0];
            vm.ToggleCommand.Execute(first);
            window.UpdateLayout();
            Assert.Equal(original.Skip(1).Append(first), vm.Rows);
            vm.ToggleCommand.Execute(first);
            window.UpdateLayout();
            Assert.Equal(original, vm.Rows);
            for (var i = 0; i < original.Length; i++)
                Assert.Same(original[i], list.Items[i]);
            var button = PlanSwitch(PlanItem(list, first)!);
            vm.SearchText = "Plan 0";
            vm.ToggleCommand.Execute(original[1]);
            window.UpdateLayout();
            vm.ToggleCommand.Execute(original[2]);
            window.UpdateLayout();
            Assert.Equal(new[] { 0, 3, 4, 5, 1, 2 }.Select(i => original[i]), vm.Rows);
            Assert.Same(button, PlanSwitch(PlanItem(list, first)!));
            vm.ToggleCommand.Execute(original[1]);
            vm.ToggleCommand.Execute(original[2]);
            Flush(window);
            Assert.Equal(original, vm.Rows);
        }));

    [Fact]
    public Task Schedule_rows_respect_reduced_motion_and_do_not_animate_unchanged_order() =>
        session.Run(folder => WithPlans(folder, "Light", 1, 2, false, (window, vm, list) =>
        {
            var first = vm.Rows[0];
            Click(window, PlanSwitch(PlanItem(list, first)!));
            Assert.Same(first, vm.Rows[1]);
            Assert.IsNotType<TranslateTransform>(PlanItem(list, first)!.RenderTransform);
            Environment.SetEnvironmentVariable("TENTTIMER_REDUCED_MOTION", null);
            Click(window, PlanSwitch(PlanItem(list, first)!));
            PumpUntil(() => PlanItem(list, first)?.RenderTransform is not TranslateTransform);
            vm.ToggleCommand.Execute(vm.Rows[^1]);
            window.UpdateLayout();
            Assert.True(vm.Rows[^1].IsPaused);
            Assert.All(list.GetRealizedContainers(), item => Assert.IsNotType<TranslateTransform>(item.RenderTransform));
        }));
}
