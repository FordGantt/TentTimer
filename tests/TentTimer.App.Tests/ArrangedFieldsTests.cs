using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using static TentTimer.App.Personalization.LayoutOperations;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    static ThemeProfile FreeFields()
    {
        var layout = Combine(LayoutRegistry.Default, "nav.all", "nav.upcoming");
        layout = Combine(layout, "edit.action", "edit.time");
        layout = Hide(layout, "edit.when");
        return ThemeProfile.Default with
        {
            Modules = [.. layout.Select(s => s with
            {
                Frame = s.Id switch
                {
                    "nav.create" => new(20, 20, 166, 76, 212),
                    "nav.about" => new(38, 124, 152, 80, 212),
                    "nav.all" or "nav.upcoming" => new(4, 240, 200, 154, 212),
                    "nav.past" => new(0, 940, 212, 70, 212),
                    "edit.name" => new(4, 16, 162, 84, 460),
                    "edit.quick" => new(184, 16, 266, 206, 460),
                    "edit.action" or "edit.time" => new(50, 260, 360, 300, 460),
                    "edit.when" => new(4, 16, 450, 180, 460), // Deliberately overlaps when revealed.
                    _ => null,
                },
            })],
        };
    }

    [Fact]
    public Task Free_frames_move_live_hit_targets_and_refit_the_rail_and_editor() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var saved = FreeFields();
        ThemeStore.Commit(services, saved);
        var window = new MainWindow { Width = 1200, Height = 800 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        window.SetRenderScaling(1.25);
        Flush(window);
        var nav = Get<Sidebar>(window, "SideNavigation");
        var buttons = Get<Panel>(nav, "NavigationItems");
        var scroll = Get<ScrollViewer>(nav, "NavigationScroll");
        var create = Get<Button>(nav, "NewButton");
        var settings = Get<Button>(nav, "NavSettings");
        var about = Get<Button>(nav, "NavAbout");
        Assert.InRange(create.Bounds.Top, 19, 21);
        Assert.InRange(create.Bounds.Height, 75, 77);
        Assert.True(create.Bounds.Left > 10 && create.Bounds.Right < buttons.Bounds.Width - 10);
        Assert.InRange(about.Bounds.Top, 123, 125);
        Capture(window, "free-navigation");
        var outside = AtPart(window, create, -.05, .5);
        window.MouseMove(outside);
        window.MouseDown(outside, MouseButton.Left);
        window.MouseUp(outside, MouseButton.Left);
        Flush(window);
        Assert.False(vm.IsEditorOpen);
        Click(window, Get<Button>(nav, "NavUpcoming"));
        Assert.True(vm.IsUpcomingPage);
        // The sparse last row folds into a free spot when all rows fit. A much shorter
        // window must scroll, while Settings remains anchored outside that scroll viewer.
        Assert.True(Get<Button>(nav, "NavPast").Bounds.Bottom <= scroll.Viewport.Height + 1);
        Assert.Equal(0, scroll.Offset.Y);
        window.Height = 480;
        Flush(window);
        var pinned = Centre(window, settings);
        scroll.ScrollToEnd();
        Flush(window);
        Assert.True(scroll.Offset.Y > 0);
        Assert.Equal(pinned, Centre(window, settings));
        Click(window, settings);
        Assert.True(vm.IsSettings);
        scroll.ScrollToHome();
        window.Height = 800;
        window.Width = 720;
        window.SetRenderScaling(1.5);
        Flush(window);
        Assert.InRange(about.Bounds.Width, 25, 60);
        Assert.True(about.Bounds.Right <= buttons.Bounds.Width + 1);
        Click(window, about);
        Assert.True(vm.IsAbout);

        window.Width = 1200;
        Flush(window);
        Click(window, create);
        Assert.True(vm.IsEditorOpen);
        var editor = Get<ScheduleEditor>(window, "Editor");
        var fields = Get<Panel>(editor, "Fields");
        var name = Get<TextBox>(editor, "ScheduleName");
        var quick = Get<StackPanel>(editor, "QuickRow");
        var nameBox = Assert.IsType<Border>(name.Parent);
        var quickBox = Assert.IsType<Border>(quick.Parent);
        var actionBox = Assert.IsType<Border>(Get<StackPanel>(editor, "ActionRow").Parent);
        var timeBox = Assert.IsType<Border>(Get<StackPanel>(editor, "TimeRow").Parent);
        Assert.InRange(nameBox.Bounds.Top, 15, 17);
        Assert.InRange(nameBox.Bounds.Height, 83, 85);
        Assert.True(nameBox.Bounds.Right < quickBox.Bounds.Left);
        Assert.InRange(quickBox.Bounds.Top, 15, 17);
        Assert.InRange(Math.Abs(actionBox.Bounds.Bottom - timeBox.Bounds.Top), 0, 1);
        Assert.Equal(actionBox.Bounds.Width, timeBox.Bounds.Width);
        Capture(window, "free-fields");
        name.Text = "保持输入";
        var presets = quick.GetVisualDescendants().OfType<Button>();
        Click(window, presets.Single(b => Equals(b.CommandParameter, "08:00")));
        Assert.Equal(TimeSpan.FromHours(8), vm.Time);
        Click(window, Get<Button>(editor, "ShowAllFieldsButton"));
        Assert.True(Get<StackPanel>(editor, "PeriodRow").IsEffectivelyVisible);
        window.Width = 420;
        window.SetRenderScaling(2);
        Flush(window);
        foreach (var child in fields.Children)
        {
            Assert.True(child.Bounds.Left >= -1 && child.Bounds.Right <= fields.Bounds.Width + 1);
            Assert.True(child.Bounds.Bottom <= fields.Bounds.Height + 1);
            foreach (var other in fields.Children.Where(c => c != child))
            {
                var overlap = child.Bounds.Intersect(other.Bounds);
                Assert.True(overlap.Width <= 1 || overlap.Height <= 1);
            }
        }
        Assert.Equal("保持输入", vm.Name);
        var late = presets.Single(b => Equals(b.CommandParameter, "22:00"));
        late.BringIntoView();
        Click(window, late);
        Assert.Equal(TimeSpan.FromHours(22), vm.Time);
        Assert.True(saved.Normalize().Matches(vm.ActiveProfile));
        Press(window, PhysicalKey.Escape);
        Assert.True(vm.Dialog?.IsDiscardEditor);
        Click(window, Get<Button>(window, "ConfirmDialog"));
        vm.SelectedTheme = ThemeChoice.Light;
        Flush(window);
        Assert.Same(Get<Grid>(nav, "NavigationGrid"), create.Parent);
        Press(window, PhysicalKey.N, RawInputModifiers.Control);
        Assert.False(Get<Button>(editor, "ShowAllFieldsButton").IsVisible);
        Assert.True(nameBox.Bounds.Width > 250);
        Assert.Equal(0, backend.Calls);
        window.Close();
    });

    [Fact]
    public Task Free_navigation_and_editor_previews_use_draft_coordinates_without_running_commands() =>
        session.Run(folder =>
        {
            var (services, _, backend, _) = Fixture(folder);
            var window = new MainWindow { Width = 1200, Height = 800 };
            using var vm = new MainViewModel(services, new Updater(services.Log));
            window.DataContext = vm;
            window.Show();
            var original = vm.ActiveProfile;
            vm.CustomizeCommand.Execute(null);
            var studio = CurrentStudio(window);
            vm.Studio!.SetModules(FreeFields().Modules);
            var pages = Get<ComboBox>(studio, "PageChoice");
            var preview = window.SceneGuard;
            pages.SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.Navigation);
            Click(window, Get<Button>(studio, "PreviewButton"));
            var nav = window.SideNavigation;
            var create = Get<Button>(nav, "NewButton");
            Assert.InRange(create.Bounds.Top, 19, 21);
            Assert.False(preview.IsHitTestVisible);
            Click(window, create);
            Assert.False(vm.IsEditorOpen);
            Click(window, Get<Button>(studio, "PreviewButton"));
            pages.SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.Editor);
            Click(window, Get<Button>(studio, "PreviewButton"));
            var editor = window.Editor;
            var name = Assert.IsType<Border>(Get<TextBox>(editor, "ScheduleName").Parent);
            Assert.InRange(name.Bounds.Top, 15, 17);
            Assert.InRange(name.Bounds.Height, 83, 85);
            Assert.False(Get<StackPanel>(editor, "PeriodRow").IsEffectivelyVisible);
            Assert.True(original.Matches(vm.ActiveProfile));
            vm.Studio.Undo();
            vm.CancelStudioCommand.Execute(null);
            Assert.Equal(0, backend.Calls);
            window.Close();
        });

    [Fact]
    public Task Rearranged_controls_keep_commands_and_revealing_fields_is_temporary() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var layout = Move(LayoutRegistry.Default, "nav.about", LayoutPage.Navigation, "nav.create");
        layout = Combine(layout, "nav.all", "nav.upcoming");
        layout = Resize(layout, "nav.all", 3, 3);
        layout = Hide(layout, "nav.past");
        layout = Move(layout, "edit.quick", LayoutPage.Editor, "edit.action");
        layout = Combine(layout, "edit.quick", "edit.action");
        layout = Resize(layout, "edit.quick", 3, 1);
        layout = Hide(layout, "edit.name");
        layout = Hide(layout, "edit.time");
        var saved = ThemeProfile.Default with { Modules = layout };
        ThemeStore.Commit(services, saved);

        var window = new MainWindow { Width = 1200, Height = 800 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        Flush(window);
        var nav = Get<Sidebar>(window, "SideNavigation");
        var about = Get<Button>(nav, "NavAbout");
        var create = Get<Button>(nav, "NewButton");
        var all = Get<Button>(nav, "NavAll");
        var upcoming = Get<Button>(nav, "NavUpcoming");
        Assert.True(Centre(window, about).Y < Centre(window, create).Y);
        Assert.True(all.Bounds.Height > upcoming.Bounds.Height);
        Assert.Same(all.Parent, upcoming.Parent);
        Assert.False(Get<Button>(nav, "NavPast").IsEffectivelyVisible);
        Capture(window, "arranged-navigation");
        Click(window, about);
        Assert.True(vm.IsAbout);
        Click(window, upcoming);
        Assert.True(vm.IsUpcomingPage);

        Click(window, create);
        Assert.True(vm.IsEditorOpen);
        var editor = Get<ScheduleEditor>(window, "Editor");
        var name = Get<TextBox>(editor, "ScheduleName");
        var time = Get<TimeInput>(editor, "TimeField");
        var quick = Get<StackPanel>(editor, "QuickRow");
        var actions = Get<ListBox>(editor, "ActionChoices");
        var reveal = Get<Button>(editor, "ShowAllFieldsButton");
        Assert.True(Centre(window, quick).Y < Centre(window, actions).Y);
        Assert.False(name.IsEffectivelyVisible);
        Assert.False(time.IsEffectivelyVisible);
        Assert.True(reveal.IsEffectivelyVisible);
        Capture(window, "arranged-fields");

        var preset = quick.GetVisualDescendants().OfType<Button>().Single(b => Equals(b.CommandParameter, "08:00"));
        Click(window, preset);
        Assert.Equal(TimeSpan.FromHours(8), vm.Time);
        Click(window, reveal);
        Assert.True(name.IsEffectivelyVisible);
        Assert.True(time.IsEffectivelyVisible);
        Assert.False(reveal.IsEffectivelyVisible);
        Assert.Equal("08", Get<TextBox>(time, "HoursBox").Text);
        name.Text = "临时预览";
        Flush(window);
        Assert.Equal("临时预览", vm.Name);
        Assert.True(saved.Matches(vm.ActiveProfile));
        Press(window, PhysicalKey.Escape);
        Assert.True(vm.Dialog?.IsDiscardEditor);
        Click(window, Get<Button>(window, "ConfirmDialog"));
        Click(window, create);
        Assert.True(reveal.IsEffectivelyVisible);
        Assert.False(name.IsEffectivelyVisible);
        Press(window, PhysicalKey.Escape);

        vm.SelectedTheme = ThemeChoice.Light;
        Flush(window);
        Assert.True(Centre(window, about).Y > Centre(window, create).Y);
        Assert.True(Get<Button>(nav, "NavPast").IsEffectivelyVisible);
        Click(window, create);
        Assert.False(reveal.IsEffectivelyVisible);
        Assert.True(name.IsEffectivelyVisible);
        Assert.True(Centre(window, actions).Y < Centre(window, quick).Y);
        Assert.Equal(0, backend.Calls);
        window.Close();
    });

    [Fact]
    public Task Fully_hidden_navigation_still_exposes_settings_and_schedule_fields_can_be_revealed() =>
        session.Run(folder =>
        {
            var (services, _, backend, _) = Fixture(folder);
            var layout = LayoutRegistry.Default;
            foreach (var item in LayoutRegistry.Default.Where(s => s.Page is LayoutPage.Navigation or LayoutPage.Editor))
                layout = Hide(layout, item.Id);
            ThemeStore.Commit(services, ThemeProfile.Default with { Modules = layout });

            var window = new MainWindow { Width = 680, Height = 510 };
            using var vm = new MainViewModel(services, new Updater(services.Log));
            window.DataContext = vm;
            window.Show();
            Flush(window);
            var rail = Get<Sidebar>(window, "SideNavigation");
            Assert.False(Get<Button>(rail, "NavAll").IsEffectivelyVisible);
            Click(window, Get<Button>(rail, "NavSettings"));
            Assert.True(vm.IsSettings);

            vm.NavigateCommand.Execute(MainViewModel.FilterAll);
            window.Width = 420;
            window.Height = 480;
            Flush(window);
            Click(window, Get<Button>(window, "MenuButton"));
            var menu = Get<Sidebar>(window, "CompactNav");
            Assert.False(Get<Button>(menu, "NavAll").IsEffectivelyVisible);
            Click(window, Get<Button>(menu, "NavSettings"));
            Assert.True(vm.IsSettings);

            Press(window, PhysicalKey.N, RawInputModifiers.Control);
            var editor = Get<ScheduleEditor>(window, "Editor");
            Assert.True(vm.IsEditorOpen);
            Assert.False(Get<TextBox>(editor, "ScheduleName").IsEffectivelyVisible);
            Centre(window, Get<Button>(editor, "SaveButton"));
            Click(window, Get<Button>(editor, "ShowAllFieldsButton"));
            Assert.True(Get<TextBox>(editor, "ScheduleName").IsEffectivelyVisible);
            Assert.True(Get<ListBox>(editor, "ActionChoices").IsEffectivelyVisible);
            Assert.Equal(0, backend.Calls);
            window.Close();
        });
}
