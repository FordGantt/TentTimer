using Avalonia;
using Avalonia.Automation.Peers;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Media.Imaging;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    static Rect WindowRect(MainWindow window, Control control) =>
        new(control.TranslatePoint(default, window)!.Value, control.Bounds.Size);

    static Dictionary<string, Rect> LivePlacement(MainWindow window) =>
        window.LiveBoard.Placements.ToDictionary(b => b.Slot.Id,
            b => new Rect(window.LiveBoard.TranslatePoint(b.Bounds.Position, window)!.Value, b.Bounds.Size));

    static void SameScreenRect(MainWindow window, Rect expected, Rect bounds)
    {
        // Coordinate conversions may add the same floating-point summands in a different order.
        // Check all four edges to a millionth of a DIP and at native device pixel precision.
        foreach (var (a, b) in new[] { (expected.X, bounds.X), (expected.Y, bounds.Y),
            (expected.Right, bounds.Right), (expected.Bottom, bounds.Bottom) })
        {
            Assert.Equal(a, b, 6);
            Assert.Equal(Math.Round(a * window.RenderScaling), Math.Round(b * window.RenderScaling));
        }
    }

    static void VerifyHandles(MainWindow window, PersonalizationStudio studio)
    {
        Assert.True(studio.Board.IsEffectivelyVisible);
        var actual = LivePlacement(window);
        Assert.NotEmpty(actual);
        Assert.Equal(actual.Count, studio.Board.Placements.Count());
        foreach (var (slot, rect) in studio.Board.Placements)
        {
            var bounds = new Rect(studio.Board.TranslatePoint(rect.Position, window)!.Value, rect.Size);
            SameScreenRect(window, actual[slot.Id], bounds);
            var handle = studio.Board.Find(slot.Id)!;
            if (slot.Group is null) SameScreenRect(window, actual[slot.Id], WindowRect(window, handle));
        }
    }

    [Theory]
    [InlineData(1260, 850, 1d, "zh-Hans")]
    [InlineData(1200, 800, 1.25, "zh-Hans")]
    [InlineData(950, 720, 1.5, "ar")]
    [InlineData(680, 540, 1.75, "de")]
    [InlineData(420, 480, 2d, "en")]
    public Task InPlace_floating_tools_leave_every_card_at_its_applied_window_coordinates(
        int width, int height, double scale, string language) => session.Run(folder =>
    {
        var (services, _, backend, login) = Fixture(folder);
        var window = new MainWindow { Width = width, Height = height };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.SelectedLanguage = UiText.Preference(language);
        window.SetRenderScaling(scale);
        Flush(window);
        var original = services.Settings;
        var native = WindowRect(window, window.Schedules.ClockModule);
        var guard = ControlAutomationPeer.CreatePeerForElement(window.SceneGuard)!;
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        SameScreenRect(window, native, WindowRect(window, studio.Board.Find("clock")!));
        Assert.True(window.SceneGuard.Guarded);
        Assert.Empty(guard.GetChildren());
        var panel = studio.Workbench;
        var before = panel.Bounds;
        var origin = Centre(window, studio.PanelGrip);
        var rtl = origin.X > width / 2d;
        DragBetween(window, origin, new Point(rtl ? 5 : width - 5, height - 3));
        Assert.NotEqual(before.Position, panel.Bounds.Position);
        Assert.True(new Rect(window.ClientSize).Contains(panel.Bounds));
        Assert.Equal(native, WindowRect(window, window.Schedules.ClockModule));
        Click(window, studio.CollapseButton);
        Assert.True(panel.Bounds.Height <= 60);
        Assert.True(studio.QuickSave.IsEffectivelyVisible);
        Assert.False(studio.InspectorScroll.IsEffectivelyVisible);
        var compact = panel.Bounds;
        DragBetween(window, Centre(window, studio.PanelGrip), new Point(rtl ? width - 3 : 3, 2));
        Assert.NotEqual(compact.Position, panel.Bounds.Position);
        Assert.True(new Rect(window.ClientSize).Contains(panel.Bounds));
        Press(window, PhysicalKey.F4);
        Assert.True(studio.InspectorScroll.IsEffectivelyVisible);
        Assert.False(vm.Studio!.CanUndo);
        Assert.False(vm.Studio.Dirty);
        Assert.Equal(original, services.Settings);
        Click(window, studio.FreeButton);
        Assert.True(studio.Board.Free);
        VerifyHandles(window, studio);
        var draft = vm.Studio.Draft;
        var expected = LivePlacement(window);
        var viewport = WindowRect(window, window.BoardScroll);
        var sameClock = window.LiveBoard.Find("clock");
        Click(window, studio.CollapseButton);
        DragBetween(window, Centre(window, studio.PanelGrip), new Point(rtl ? 2 : width - 2, height - 2));
        Assert.Equal(expected, LivePlacement(window));
        VerifyHandles(window, studio);
        Click(window, studio.PreviewButton);
        Assert.False(studio.Board.IsHitTestVisible);
        Assert.False(studio.EditingLayer.IsVisible);
        Assert.Equal(viewport, WindowRect(window, window.BoardScroll));
        Assert.Equal(expected, LivePlacement(window));
        Assert.Same(draft, vm.Studio.Draft);
        Assert.Equal(original, services.Settings);
        Click(window, studio.QuickSave);
        Assert.False(vm.IsCustomizing);
        Assert.False(window.SceneGuard.Guarded);
        Assert.True(window.SceneGuard.IsHitTestVisible);
        Assert.Equal(viewport, WindowRect(window, window.BoardScroll));
        Assert.Equal(expected, LivePlacement(window));
        Assert.True(vm.ActiveProfile.Matches(draft));
        Assert.Same(sameClock, window.LiveBoard.Find("clock"));
        vm.DismissCommand.Execute(null);
        vm.CustomizeCommand.Execute(null);
        studio = CurrentStudio(window);
        VerifyHandles(window, studio);
        Assert.Equal(expected, LivePlacement(window));
        Assert.Same(sameClock, window.LiveBoard.Find("clock"));
        Assert.False(vm.Studio!.Dirty);
        Click(window, studio.StudioBack);
        Assert.False(vm.IsCustomizing);
        Assert.False(vm.ShowUnsaved);
        Assert.False(login.IsEnabled);
        Assert.Equal(0, backend.Calls);
        window.Close();
    });

    [Fact]
    public Task InPlace_settings_preview_pixels_and_scroll_survive_apply_and_discard() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var window = new MainWindow { Width = 1200, Height = 800 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.SelectedLanguage = UiText.Preference("zh-Hans");
        window.SetRenderScaling(1.25);
        vm.NavigateCommand.Execute("Settings");
        Flush(window);
        var preferences = window.Preferences.SettingsScroll;
        preferences.Offset = new Vector(0, 72);
        Flush(window);
        var initial = preferences.Offset;
        var field = WindowRect(window, window.Preferences.WarningRow);
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        SameScreenRect(window, field, WindowRect(window, studio.Board.Find("warning")!));
        Click(window, studio.FreeButton);
        var scroll = window.BoardScroll;
        scroll.Offset = new Vector(0, 112);
        Flush(window);
        Assert.True(scroll.Offset.Y > 0);
        VerifyHandles(window, studio);
        Click(window, studio.PreviewButton);
        var image = Pixels(scroll);
        var locations = LivePlacement(window);
        var offset = scroll.Offset;
        Click(window, studio.QuickSave);
        vm.DismissCommand.Execute(null);
        Flush(window);
        Assert.Equal(offset, scroll.Offset);
        Assert.Equal(locations, LivePlacement(window));
        Assert.True(image.AsSpan().SequenceEqual(Pixels(scroll)), "The actual page changed after removing the editing layer.");
        var profile = vm.ActiveProfile;
        vm.CustomizeCommand.Execute(null);
        studio = CurrentStudio(window);
        Assert.Equal(offset, scroll.Offset);
        Assert.Equal(locations, LivePlacement(window));
        studio.PageChoice.SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.Home);
        Click(window, studio.FreeButton);
        Click(window, studio.StudioBack);
        Assert.True(vm.ShowUnsaved);
        Click(window, studio.DiscardButton);
        Assert.True(vm.IsSettings);
        Assert.True(vm.ActiveProfile.Matches(profile));
        Assert.Equal(offset, scroll.Offset);
        Assert.Equal(locations, LivePlacement(window));
        Assert.True(initial.Y > 0);
        Assert.Equal(0, backend.Calls);
        window.Close();

        static byte[] Pixels(Control view)
        {
            const double scale = 1.25;
            using var bitmap = new RenderTargetBitmap(PixelSize.FromSize(view.Bounds.Size, scale), new Vector(120, 120));
            bitmap.Render(view);
            using var stream = new MemoryStream();
            bitmap.Save(stream, PngBitmapEncoderOptions.Default);
            return stream.ToArray();
        }
    });

    static void CaptureComposited(MainWindow window, PersonalizationStudio studio, string name)
    {
        Flush(window);
        var panel = WindowRect(window, studio.Workbench);
        foreach (var item in studio.TopTools.Children.Where(c => c.IsEffectivelyVisible))
            Assert.True(panel.Contains(WindowRect(window, item)), $"{item.Name}: {WindowRect(window, item)} in {panel}");
        if (Environment.GetEnvironmentVariable("TENTTIMER_TEST_ARTIFACTS") is not { Length: > 0 } output) return;
        Directory.CreateDirectory(output);
        using var image = window.CaptureRenderedFrame();
        Assert.NotNull(image);
        image.Save(Path.Combine(output, name + ".png"), PngBitmapEncoderOptions.Default);
    }

    [Fact]
    public Task InPlace_real_navigation_and_schedule_sheet_retain_dimensions_including_the_compact_menu() =>
        session.Run(folder =>
        {
            var (services, _, backend, _) = Fixture(folder);
            var window = new MainWindow { Width = 1180, Height = 780 };
            using var vm = new MainViewModel(services, new Updater(services.Log));
            window.DataContext = vm;
            window.Show();
            window.SetRenderScaling(1.25);
            vm.CustomizeCommand.Execute(null);
            var studio = CurrentStudio(window);
            var session = vm.Studio!;
            session.SetModules(FreeFields().Modules);
            studio.PageChoice.SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.Navigation);
            Flush(window);
            var real = window.SideNavigation;
            var button = real.Module("nav.about");
            var handle = studio.Board.Find("nav.about")!;
            Assert.Same(button, handle.Target);
            SameScreenRect(window, WindowRect(window, button), WindowRect(window, handle));
            var from = Centre(window, handle);
            var first = WindowRect(window, button);
            DragBetween(window, from, from + new Point(0, 16));
            Assert.NotEqual(first, WindowRect(window, button));
            var saved = session.Draft;
            var navRect = WindowRect(window, button);
            Click(window, studio.CollapseButton);
            DragBetween(window, Centre(window, studio.PanelGrip), new Point(1168, 764));
            var panel = studio.Workbench;
            foreach (var width in new[] { 820, 420, 1110, 420 })
            {
                window.Width = width;
                window.Height = width == 420 ? 480 : 760;
                Flush(window);
                Assert.True(new Rect(window.ClientSize).Contains(panel.Bounds));
                Assert.Equal(width == 420, window.CompactMenu.IsEffectivelyVisible);
                var bar = width == 420 ? window.CompactNav : real;
                Assert.Same(bar.Module("nav.about"), studio.Board.Find("nav.about")!.Target);
                SameScreenRect(window, WindowRect(window, bar.NavigationItems), new Rect(
                    studio.Board.TranslatePoint(default, window)!.Value, bar.NavigationItems.Bounds.Size));
                Assert.True(saved.Matches(session.Draft));
            }
            var phoneRect = WindowRect(window, window.CompactNav.Module("nav.about"));
            CaptureComposited(window, studio, "inplace-phone-nav");
            window.Width = 1180;
            window.Height = 780;
            Flush(window);
            Click(window, studio.CollapseButton);
            studio.PageChoice.SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.Editor);
            Flush(window);
            Assert.True(window.SheetHost.IsEffectivelyVisible);
            Assert.False(vm.IsEditorOpen);
            Assert.Same(window.Editor.Field("edit.name"), studio.Board.Find("edit.name")!.Target);
            Click(window, studio.CollapseButton);
            from = Centre(window, studio.Board.Find("edit.name")!);
            var original = WindowRect(window, window.Editor.Field("edit.name"));
            DragBetween(window, from, from + new Point(0, 18));
            var edited = WindowRect(window, window.Editor.Field("edit.name"));
            Assert.NotEqual(original, edited);
            SameScreenRect(window, edited, WindowRect(window, studio.Board.Find("edit.name")!));
            var sheet = WindowRect(window, window.EditorSheet);
            CaptureComposited(window, studio, "inplace-editor");
            Click(window, studio.QuickSave);
            Assert.False(window.ModalLayer.IsVisible);
            Assert.False(vm.IsEditorOpen);
            Assert.Equal(navRect, WindowRect(window, button));
            vm.NewScheduleCommand.Execute(null);
            Flush(window);
            Assert.True(vm.IsEditorOpen);
            Assert.Equal(sheet, WindowRect(window, window.EditorSheet));
            Assert.Equal(edited, WindowRect(window, window.Editor.Field("edit.name")));
            vm.CancelEditCommand.Execute(null);
            window.Width = 420;
            window.Height = 480;
            Flush(window);
            Click(window, window.MenuButton);
            Assert.True(window.CompactMenu.IsVisible);
            Assert.Equal(phoneRect, WindowRect(window, window.CompactNav.Module("nav.about")));
            Press(window, PhysicalKey.Escape);
            Assert.False(window.CompactMenu.IsVisible);
            Click(window, window.MenuButton);
            Click(window, window.CompactNav.NavSettings);
            Assert.True(vm.IsSettings);
            Assert.False(window.CompactMenu.IsVisible);
            Assert.Equal(0, backend.Calls);
            window.Close();
        });

    [Fact]
    public Task InPlace_dragging_the_real_scroll_thumb_tracks_handles_and_never_changes_settings() =>
        session.Run(folder =>
        {
            var (services, _, backend, _) = Fixture(folder);
            var window = new MainWindow { Width = 1100, Height = 640 };
            using var vm = new MainViewModel(services, new Updater(services.Log));
            window.DataContext = vm;
            window.Show();
            window.SetRenderScaling(1.25);
            vm.NavigateCommand.Execute("Settings");
            var original = services.Settings;
            var entryOffset = window.Preferences.SettingsScroll.Offset;
            vm.CustomizeCommand.Execute(null);
            var studio = CurrentStudio(window);

            void Exercise(ScrollViewer scroll)
            {
                var bar = scroll.GetVisualDescendants().OfType<ScrollBar>().Single(b =>
                    b.Name == "PART_VerticalScrollBar" && b.FindAncestorOfType<ScrollViewer>() == scroll);
                var track = bar.GetVisualDescendants().OfType<Track>().Single(t => t.IsEffectivelyVisible);
                var thumb = Centre(window, track.Thumb!);
                var before = scroll.Offset.Y;
                DragBetween(window, thumb, thumb + new Point(0, 38));
                Assert.True(scroll.Offset.Y > before);
                var after = scroll.Offset.Y;
                Click(window, track.IncreaseButton!);
                Assert.True(scroll.Offset.Y > after);
                Click(window, track.DecreaseButton!);
                Assert.True(scroll.Offset.Y < after + 1);
                Assert.Equal(original, services.Settings);
                Assert.False(vm.IsEditorOpen);
            }

            Exercise(window.Preferences.SettingsScroll);
            SameScreenRect(window, WindowRect(window, window.Preferences.WarningRow),
                WindowRect(window, studio.Board.Find("warning")!));
            Assert.False(vm.Studio!.Dirty);
            Click(window, studio.FreeButton);
            var draft = vm.Studio.Draft;
            Exercise(window.BoardScroll);
            VerifyHandles(window, studio);
            Click(window, studio.PreviewButton);
            Exercise(window.BoardScroll);
            Assert.Same(draft, vm.Studio.Draft);
            Click(window, studio.StudioBack);
            Click(window, studio.DiscardButton);
            Assert.Equal(entryOffset, window.Preferences.SettingsScroll.Offset);
            Assert.Equal(original, services.Settings);
            Assert.Equal(0, backend.Calls);
            window.Close();
        });

    [Fact]
    public Task InPlace_initial_field_order_and_pinned_create_group_survive_the_phone_breakpoint() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var window = new MainWindow { Width = 1180, Height = 780 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        window.SetRenderScaling(1.25);
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        foreach (var target in new[] { LayoutPage.Editor, LayoutPage.Navigation })
        {
            studio.PageChoice.SelectedIndex = LayoutRegistry.Pages.IndexOf(target);
            Click(window, studio.FreeButton);
            Assert.True(studio.Board.Free);
            var ordered = LayoutRegistry.Default.Where(s => s.Page == target).Select(s => s.Id);
            var visible = studio.Board.Placements.OrderBy(p => p.Bounds.Y).Select(p => p.Slot.Id);
            Assert.Equal(ordered, visible);
            InsideCanvas(studio.Board);
        }
        var edit = vm.Studio!;
        edit.SetModules(LayoutOperations.Combine(edit.Draft.Modules, "nav.all", "nav.create"));
        Flush(window);
        var saved = edit.Draft;
        window.Width = 420;
        window.Height = 480;
        Flush(window);
        Assert.True(window.CompactMenu.IsVisible);
        Assert.True(window.NewCompact.IsVisible);
        Assert.False(window.CompactNav.NewButton.IsEffectivelyVisible);
        Assert.True(studio.Board.Find("nav.all")!.IsEffectivelyVisible);
        Assert.True(studio.Board.BoundsOf(studio.Board.Find("nav.all")!.Slot).HasValue);
        Assert.True(saved.Matches(edit.Draft));
        Click(window, studio.StudioCancel);
        Click(window, studio.DiscardButton);
        Assert.False(window.CompactMenu.IsVisible);
        Assert.False(vm.IsCustomizing);
        Assert.Equal(0, backend.Calls);
        window.Close();
    });

    [Fact]
    public Task InPlace_native_scrolling_does_not_put_invisible_actions_over_the_clock_or_trigger_a_plan() =>
        session.Run(folder =>
        {
            var (services, _, backend, _) = Fixture(folder);
            var window = new MainWindow { Width = 420, Height = 480 };
            using var vm = new MainViewModel(services, new Updater(services.Log));
            window.DataContext = vm;
            window.Show();
            vm.CustomizeCommand.Execute(null);
            var studio = CurrentStudio(window);
            Click(window, studio.CollapseButton);
            var list = window.Schedules.EmptyQuickActions;
            Assert.True(list.Extent.Height > list.Viewport.Height);
            list.ScrollToEnd();
            Flush(window);
            var clock = studio.Board.Find("clock")!;
            var quick = studio.Board.Tiles.Where(t => t.Slot.Id.StartsWith("quick.", StringComparison.Ordinal));
            Assert.Contains(quick, t => t.IsEffectivelyVisible);
            foreach (var item in quick.Where(t => t.IsEffectivelyVisible))
            {
                var box = WindowRect(window, item);
                Assert.False(box.Intersects(WindowRect(window, clock)));
                Assert.True(WindowRect(window, list).Inflate(1).Contains(box));
            }
            Click(window, clock);
            Assert.Contains("selected", clock.Classes);
            Assert.False(vm.IsEditorOpen);
            Assert.False(vm.Studio!.Dirty);
            Click(window, studio.StudioBack);
            Assert.False(vm.IsCustomizing);
            Assert.Equal(0, backend.Calls);
            window.Close();
        });
}
