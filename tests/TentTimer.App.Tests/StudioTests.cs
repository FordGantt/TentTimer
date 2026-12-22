using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Styling;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;
using SkiaSharp;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    static PersonalizationStudio CurrentStudio(Window window)
    {
        Flush(window);
        return Assert.Single(window.GetVisualDescendants().OfType<PersonalizationStudio>());
    }

    static Point AtPart(Window window, Control item, double x, double y) =>
        item.TranslatePoint(new Point(item.Bounds.Width * x, item.Bounds.Height * y), window)!.Value;

    static void DragBetween(Window window, Point start, Point end, Action? midway = null)
    {
        window.MouseMove(start);
        window.MouseDown(start, MouseButton.Left);
        window.MouseMove(end, RawInputModifiers.LeftMouseButton);
        Flush(window);
        midway?.Invoke();
        window.MouseUp(end, MouseButton.Left);
        Flush(window);
    }

    [Fact]
    public Task Studio_opens_from_settings_and_guards_every_exit_until_an_explicit_choice() => session.Run(folder =>
    {
        var (services, _, backend, login) = Fixture(folder);
        var window = new MainWindow { Width = 1200, Height = 800 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.NavigateCommand.Execute("Settings");
        var page = Get<SettingsPage>(window, "Preferences");
        var custom = Get<Button>(page, "ChooseCustom");
        Capture(window, "studio-settings");
        Click(window, custom);
        var studio = CurrentStudio(window);
        Assert.False(vm.Studio!.Dirty);
        Assert.True(vm.IsLightTheme);
        Assert.True(window.Shell.IsEffectivelyVisible);
        Assert.True(window.SceneGuard.Guarded);
        Assert.Equal(LayoutRegistry.Pages.IndexOf(LayoutPage.Settings), studio.PageChoice.SelectedIndex);
        Capture(window, "studio-home");
        Click(window, Get<Button>(studio, "StudioBack"));
        Assert.False(vm.IsCustomizing);
        Assert.False(vm.ShowUnsaved);
        Assert.True(vm.IsSettings);
        Click(window, custom);
        studio = CurrentStudio(window);
        var original = services.Settings;
        Click(window, Get<Button>(studio, "CompactButton"));
        Assert.True(vm.Studio!.Dirty);
        Assert.Equal(original, services.Settings);
        Assert.False(Directory.Exists(Path.Combine(services.DataDirectory, "appearance")));
        Click(window, Get<Button>(studio, "StudioCancel"));
        Assert.True(vm.ShowUnsaved);
        Assert.True(Get<Button>(studio, "KeepButton").IsFocused);
        Capture(window, "studio-unsaved");
        Click(window, Get<Button>(studio, "KeepButton"));
        Assert.True(vm.Studio.Dirty);
        Assert.False(vm.ShowUnsaved);
        window.Close();
        Flush(window);
        Assert.True(window.IsVisible);
        Assert.True(vm.ShowUnsaved);
        Press(window, PhysicalKey.Escape);
        Assert.False(vm.ShowUnsaved);
        Assert.True(vm.IsCustomizing);
        vm.ChooseThemeCommand.Execute("Dark");
        Flush(window);
        Assert.True(vm.ShowUnsaved);
        Assert.True(vm.IsLightTheme);
        Click(window, Get<Button>(studio, "KeepButton"));
        vm.NavigateCommand.Execute("About");
        Flush(window);
        Assert.True(vm.ShowUnsaved);
        Click(window, Get<Button>(studio, "DiscardButton"));
        Assert.True(vm.IsAbout);
        Assert.False(vm.IsCustomizing);
        Assert.Equal(original, services.Settings);
        vm.CustomizeCommand.Execute(null);
        studio = CurrentStudio(window);
        Click(window, Get<Button>(studio, "HideButton"));
        Press(window, PhysicalKey.Escape);
        Assert.True(vm.ShowUnsaved);
        Click(window, Get<Button>(studio, "SaveExitButton"));
        Assert.True(vm.IsCustomTheme);
        Assert.Null(vm.Studio);
        Assert.True(vm.ActiveProfile.Modules.First(m => m.Id == "version").Hidden);
        Assert.False(vm.ActiveProfile.Modules.First(m => m.Id == "clock").Hidden);
        var saved = services.Settings;
        vm.CustomizeCommand.Execute(null);
        studio = CurrentStudio(window);
        Click(window, Get<Button>(studio, "ResetButton"));
        Assert.True(vm.Studio!.Draft.Matches(ThemeProfile.Default));
        Assert.Equal(saved, services.Settings);
        window.Close();
        Flush(window);
        Assert.True(vm.ShowUnsaved);
        Click(window, Get<Button>(studio, "DiscardButton"));
        Assert.False(window.IsVisible);
        Assert.Equal(saved, services.Settings);
        Assert.Equal(0, backend.Calls);
        Assert.False(login.IsEnabled);
    });

    [Fact]
    public Task Studio_drags_snap_combine_split_resize_hide_and_restore_without_executing_a_plan() => session.Run(folder =>
    {
        var (services, _, backend, login) = Fixture(folder);
        var window = new MainWindow { Width = 1240, Height = 830 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        var board = Get<LayoutOverlay>(studio, "Board");
        var session = vm.Studio!;
        var original = session.Draft;
        LayoutHandle Card(string id) => board.Find(id) ?? throw new InvalidOperationException(id);
        ModuleSlot Slot(string id) => session.Draft.Modules.Single(m => m.Id == id);
        Button Tool(string name) => Get<Button>(studio, name + "Button");

        // Even a pointer over the functional quick action can only select the card in the studio.
        Click(window, Assert.IsType<Button>(Card("quick.restart").Target));
        Press(window, PhysicalKey.N, RawInputModifiers.Control);
        Assert.False(vm.IsEditorOpen);
        Assert.False(session.Dirty);
        var start = Centre(window, Card("quick.restart"));
        var first = AtPart(window, Card("quick.wake"), .05, .5);
        DragBetween(window, start, first, () =>
        {
            Assert.True(Get<Border>(studio, "Ghost").IsVisible);
            Assert.False(session.Dirty);
            Assert.Equal("quick.restart", board.Placements.Skip(1).First().Slot.Id);
            Capture(window, "studio-drag");
        });
        Assert.Equal("quick.restart", session.Draft.Modules[1].Id);
        Assert.True(session.CanUndo);
        Click(window, Tool("Undo"));
        Assert.True(session.Draft.Matches(original));
        Assert.False(session.CanUndo);
        Click(window, Tool("Redo"));
        Assert.Equal("quick.restart", session.Draft.Modules[1].Id);

        DragBetween(window, Centre(window, Card("quick.restart")), Centre(window, Card("quick.sleep")));
        Assert.NotNull(Slot("quick.sleep").Group);
        Assert.Equal(Slot("quick.sleep").Group, Slot("quick.restart").Group);
        Capture(window, "studio-group");
        Click(window, Tool("Split"));
        Assert.Null(Slot("quick.sleep").Group);
        Assert.Null(Slot("quick.restart").Group);
        Click(window, Tool("ResetLayout"));
        Assert.True(session.Draft.Matches(original));

        Click(window, Card("quick.wake"));
        var handle = Centre(window, Card("quick.wake").ResizeHandle!);
        DragBetween(window, handle, handle + new Point(board.TrackWidth, 40));
        Assert.Equal(2, Slot("quick.wake").Span);
        Assert.Equal(3, Slot("quick.wake").Size);
        var resized = session.Draft;
        DragBetween(window, Centre(window, Card("quick.wake")), Centre(window, Tool("Undo")));
        Assert.True(session.Draft.Matches(resized));
        Assert.False(Get<Border>(studio, "Ghost").IsVisible);

        Click(window, Tool("Hide"));
        Assert.True(Slot("quick.wake").Hidden);
        Assert.Null(board.Find("quick.wake"));
        Click(window, Get<Button>(studio, "ComponentsTab"));
        Capture(window, "studio-library");
        var catalogue = Get<StackPanel>(studio, "Catalogue");
        var hidden = catalogue.Children.OfType<Button>().Single(b => b.Tag is ModuleSlot { Id: "quick.wake" });
        DragBetween(window, Centre(window, hidden), AtPart(window, Card("clock"), .33, .06));
        Assert.False(Slot("quick.wake").Hidden);
        Assert.Equal("quick.wake", session.Draft.Modules[0].Id);
        Assert.True(vm.IsLightTheme);
        Assert.False(vm.IsEditorOpen);
        Assert.False(login.IsEnabled);
        Assert.Equal(0, backend.Calls);
        Click(window, Get<Button>(studio, "StudioSave"));
        Assert.True(vm.IsCustomTheme);
        vm.DismissCommand.Execute(null);
        var live = Get<ModuleBoard>(window, "LiveBoard");
        Click(window, live.Find("quick.wake")!.GetVisualDescendants().OfType<Button>().Single());
        Assert.True(vm.IsEditorOpen);
        vm.CancelEditCommand.Execute(null);
        Assert.Equal(0, backend.Calls);
        window.Close();
    });

    [Fact]
    public Task Studio_cross_page_columns_hit_test_at_each_scale_and_wallpaper_persists_on_restart() => session.Run(folder =>
    {
        var (services, _, backend, login) = Fixture(folder);
        string sample = WallpaperSample(folder, "webp", SKEncodedImageFormat.Webp);
        var window = new MainWindow { Width = 1200, Height = 800 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        var editor = vm.Studio!;
        var board = Get<LayoutOverlay>(studio, "Board");
        var chooser = Get<ComboBox>(studio, "PageChoice");
        var settings = services.Settings;

        foreach (var page in Enum.GetValues<LayoutPage>())
        {
            chooser.SelectedIndex = LayoutRegistry.Pages.IndexOf(page);
            Flush(window);
            Assert.Equal(LayoutRegistry.Default.Count(m => m.Page == page), board.Tiles.Count());
            Capture(window, "studio-page-" + page);
            Click(window, Get<Button>(studio, "PreviewButton"));
            Assert.True(window.Scene.IsEffectivelyVisible);
            Assert.False(window.SceneGuard.IsHitTestVisible);
            Click(window, Get<Button>(studio, "PreviewButton"));
            Assert.True(board.IsHitTestVisible);
        }
        Assert.False(editor.Dirty);
        chooser.SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.Settings);
        Flush(window);
        var toggle = board.Find("simulation")!.Target!.GetVisualDescendants().OfType<ToggleButton>().Single();
        toggle.BringIntoView();
        Click(window, toggle);
        Assert.Equal(services.Settings, settings);
        Assert.Equal("simulation", board.Tiles.Single(t => t.Classes.Contains("selected")).Slot.Id);
        Get<ComboBox>(studio, "Destination").SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.Home);
        Flush(window);
        Assert.Equal(0, chooser.SelectedIndex);
        Assert.NotNull(board.Find("simulation"));
        var next = LayoutOperations.Move(editor.Draft.Modules, "simulation", LayoutPage.Home, "clock");
        editor.SetModules(LayoutOperations.Resize(next, "simulation", 2, 2));
        editor.SetModules(LayoutOperations.Resize(editor.Draft.Modules, "clock", 1, 2));
        Click(window, Get<Button>(studio, "WallpaperTab"));
        var panel = Get<WallpaperPanel>(studio, "WallpaperTools");
        panel.PickImage = _ => Task.FromResult<string?>(sample);
        Click(window, Get<Button>(panel, "ChooseWallpaper"));
        var surface = Get<WallpaperSurface>(window, "PreviewWallpaper");
        Settle(surface);
        Assert.True(surface.HasImage);
        Flush(window);
        var inspector = Get<ScrollViewer>(studio, "InspectorScroll");
        var overlay = Get<Slider>(panel, "OverlaySlider");
        var bottom = overlay.TranslatePoint(new Point(0, overlay.Bounds.Height), inspector)!.Value.Y;
        Assert.True(bottom <= inspector.Viewport.Height,
            $"Default wallpaper panel clipped its last slider at {bottom} in {inspector.Viewport}");
        var chosen = editor.Draft;
        Click(window, Get<Button>(studio, "WallpaperOnlyButton"));
        Assert.False(board.IsEffectivelyVisible);
        Assert.True(surface.IsEffectivelyVisible);
        Press(window, PhysicalKey.Escape);
        Assert.True(board.IsEffectivelyVisible);
        Assert.True(chosen.Matches(editor.Draft));
        Click(window, Get<Button>(panel, "BaseDark"));
        Get<ComboBox>(panel, "FitChoice").SelectedIndex = (int)WallpaperFit.Tile;
        Get<Slider>(panel, "BlurSlider").Value = 5;
        Assert.Equal(ThemeVariant.Dark, surface.ActualThemeVariant);
        Assert.Equal(ThemeVariant.Dark, studio.Workbench.ActualThemeVariant);
        Assert.Equal(ThemeVariant.Light, window.ActualThemeVariant);
        Assert.Equal(settings, services.Settings);
        Assert.False(Get<WallpaperSurface>(window, "ActiveWallpaper").HasImage);
        Click(window, Get<Button>(studio, "PreviewButton"));
        Capture(window, "studio-wall");
        Assert.False(board.IsHitTestVisible);
        Assert.Equal(WallpaperFit.Tile, editor.Draft.Wallpaper.Fit);
        Press(window, PhysicalKey.S, RawInputModifiers.Control);
        Assert.False(vm.IsCustomizing);
        Assert.True(vm.IsCustomTheme);
        Assert.Equal(ThemeVariant.Dark, window.ActualThemeVariant);
        Settle(Get<WallpaperSurface>(window, "ActiveWallpaper"));
        vm.DismissCommand.Execute(null);
        Capture(window, "studio-applied");
        window.Close();
        var saved = AppSettings.Load(Path.Combine(services.DataDirectory, "settings.json"));
        services.Settings = saved;
        var second = new MainWindow { Width = 1200, Height = 800 };
        using var reopened = new MainViewModel(services, new Updater(services.Log));
        second.DataContext = reopened;
        second.Show();
        Flush(second);
        var live = Get<ModuleBoard>(second, "LiveBoard");
        Assert.True(editor.Draft.Matches(reopened.ActiveProfile));
        var applied = Get<WallpaperSurface>(second, "ActiveWallpaper");
        Settle(applied);
        Assert.True(applied.HasImage);
        var moved = live.Find("simulation")!.GetVisualDescendants().OfType<ToggleButton>().Single();

        foreach (var (w,h,scale) in new[] { (1240,850,1d), (1010,690,1.25), (780,570,1.5), (620,520,1.75), (420,480,2d) })
        {
            second.Width = w;
            second.Height = h;
            second.SetRenderScaling(scale);
            Flush(second);
            moved.BringIntoView();
            Flush(second);
            var rects = live.Placements.Select(p => p.Bounds).ToList();
            foreach (var box in rects)
            {
                Assert.InRange(box.Right, 0, live.Bounds.Width + 1);
                Assert.DoesNotContain(rects, r => r != box && r.Intersects(box));
            }
            Assert.True(reopened.SettingDryRun);
            var edge = AtPart(second, moved, .5, -.14);
            second.MouseMove(edge);
            second.MouseDown(edge, MouseButton.Left);
            second.MouseUp(edge, MouseButton.Left);
            Flush(second);
            Assert.False(moved.IsPointerOver);
            Assert.True(reopened.SettingDryRun);
            Click(second, moved);
            Assert.True(moved.IsPointerOver);
            Assert.False(reopened.SettingDryRun);
            Click(second, moved);
            Assert.True(reopened.SettingDryRun);
            Capture(second, $"studio-restart-{w}");
        }

        File.Delete(sample);
        applied.Reload();
        Settle(applied);
        Assert.False(applied.HasImage);
        Assert.True(applied.LoadFailed);
        Assert.NotNull(live.Find("simulation"));
        reopened.CustomizeCommand.Execute(null);
        studio = CurrentStudio(second);
        Click(second, Get<Button>(studio, "ResetButton"));
        Click(second, Get<Button>(studio, "StudioSave"));
        Assert.True(reopened.ActiveProfile.Matches(ThemeProfile.Default));
        Assert.True(Get<Grid>(second, "OriginalPages").IsVisible);
        Assert.False(Get<ScrollViewer>(second, "BoardScroll").IsVisible);
        Assert.Equal(0, backend.Calls);
        Assert.False(login.IsEnabled);
        second.Close();
    });
}
