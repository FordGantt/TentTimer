using Avalonia;
using Avalonia.Automation.Peers;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;
using static TentTimer.App.Personalization.LayoutOperations;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Fact]
    public Task Studio_schedules_retains_commands_when_moved_and_hidden_search_is_safe() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var plan = new Schedule { Name = "Workday", Action = PowerAction.Restart, Time = new(20, 30) };
        Assert.Empty(services.Schedules.Save(plan));
        var calls = backend.Calls;
        var tasks = Path.Combine(services.DataDirectory, "schedules.json");
        var untouched = File.ReadAllText(tasks);
        var window = new MainWindow { Width = 1100, Height = 720 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        var session = vm.Studio!;
        session.SetModules(Move(session.Draft.Modules, "schedules", LayoutPage.About, "version"));
        session.SetModules(Move(session.Draft.Modules, "filter", LayoutPage.About, "schedules"));
        session.SetModules(Combine(session.Draft.Modules, "filter", "schedules"));
        Get<ComboBox>(studio, "PageChoice").SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.About);
        Flush(window);
        Button FindAction(ModuleBoard surface, string action)
        {
            var host = surface.Find("schedules")!;
            return host.GetVisualDescendants().OfType<Button>().Single(b => b.Classes.Contains(action) && b.IsEffectivelyVisible);
        }
        var canvas = window.LiveBoard;
        Assert.Same(canvas.Find("schedules"), studio.Board.Find("schedules")!.Target);
        Click(window, FindAction(canvas, "switch"));
        Click(window, FindAction(canvas, "remove"));
        Click(window, FindAction(canvas, "edit"));
        Press(window, PhysicalKey.N, RawInputModifiers.Control);
        Assert.False(vm.IsEditorOpen);
        Assert.False(vm.IsDialogOpen);
        Assert.Equal(untouched, File.ReadAllText(tasks));
        Assert.Equal(calls, backend.Calls);
        Click(window, Get<Button>(studio, "StudioSave"));
        Assert.Equal(untouched, File.ReadAllText(tasks));
        Assert.Equal(calls, backend.Calls);
        vm.DismissCommand.Execute(null);
        vm.NavigateCommand.Execute("About");
        Flush(window);
        var surface = Get<ModuleBoard>(window, "LiveBoard");
        Capture(window, "studio-schedules-about");
        Click(window, FindAction(surface, "edit"));
        Assert.Equal(plan.Id, vm.EditingId);
        Assert.Equal(plan.Name, vm.Name);
        vm.CancelEditCommand.Execute(null);
        Flush(window);
        Click(window, FindAction(surface, "remove"));
        Assert.True(vm.IsDialogOpen);
        vm.CloseDialogCommand.Execute(null);
        Assert.Equal(calls, backend.Calls);
        Assert.Equal(untouched, File.ReadAllText(tasks));
        Click(window, FindAction(surface, "switch"));
        Assert.False(services.Schedules.Find(plan.Id)!.Enabled);
        Assert.True(backend.Calls > calls);
        var paused = File.ReadAllText(tasks);
        var afterToggle = backend.Calls;
        vm.CustomizeCommand.Execute(null);
        vm.Studio!.SetModules(Hide(vm.Studio.Draft.Modules, "schedules"));
        vm.ApplyStudioCommand.Execute(null);
        vm.SearchText = "Work";
        Flush(window);
        Assert.True(vm.IsAll);
        Assert.True(Get<Grid>(window, "OriginalPages").IsVisible);
        Assert.Single(vm.Rows);
        vm.ClearSearchCommand.Execute(null);
        Flush(window);
        Assert.True(Get<ScrollViewer>(window, "BoardScroll").IsVisible);
        Assert.Null(surface.Find("schedules"));
        Assert.Equal(paused, File.ReadAllText(tasks));
        Assert.Equal(afterToggle, backend.Calls);
        window.Close();
    });

    [Fact]
    public Task Studio_filtered_pages_use_separate_lists_and_never_clear_history_from_the_canvas() => session.Run(folder =>
    {
        var (services, time, backend, _) = Fixture(folder);
        Assert.Empty(services.Schedules.Save(new Schedule { Name = "Standby", Action = PowerAction.Sleep, Time = new(23, 10) }));
        services.Schedules.Record(new RunRecord
        {
            Name = "Finished", Action = PowerAction.Restart, RanAt = time.GetUtcNow(), Outcome = RunOutcome.DryRun,
        });
        var calls = backend.Calls;
        var history = Path.Combine(services.DataDirectory, "history.json");
        var before = File.ReadAllText(history);
        var window = new MainWindow { Width = 1180, Height = 780 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.NavigateCommand.Execute(MainViewModel.FilterUpcoming);
        Assert.Equal("Standby", vm.Rows.Single().Name);
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        var session = vm.Studio!;
        var chooser = Get<ComboBox>(studio, "PageChoice");
        var board = Get<LayoutOverlay>(studio, "Board");
        chooser.SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.History);
        Flush(window);
        EntryRow Single(Control block) => Assert.IsType<EntryRow>(
            block.GetVisualDescendants().OfType<ListBox>().Single().Items.Cast<object>().Single());
        Assert.True(Single(board.Find("history.list")!.Target!).IsPast);
        Assert.True(vm.IsUpcomingPage);
        Assert.Equal("Standby", vm.Rows.Single().Name);
        var clear = Assert.IsType<Button>(board.Find("history.clear")!.Target);
        Click(window, clear);
        Assert.False(vm.IsDialogOpen);
        Assert.Equal(before, File.ReadAllText(history));
        var slots = Move(session.Draft.Modules, "history.list", LayoutPage.History, "history.filter");
        slots = Move(slots, "active", LayoutPage.History);
        slots = Move(slots, "upcoming.schedules", LayoutPage.Upcoming, "upcoming.clock");
        slots = Hide(slots, "upcoming.restart");
        session.SetModules(slots);
        Capture(window, "studio-history");
        chooser.SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.Upcoming);
        Flush(window);
        Assert.False(Single(board.Find("upcoming.schedules")!.Target!).IsPast);
        Assert.Null(board.Find("upcoming.restart"));
        Click(window, Get<Button>(studio, "StudioSave"));
        vm.DismissCommand.Execute(null);
        var live = Get<ModuleBoard>(window, "LiveBoard");
        Assert.Equal("Standby", Single(live.Find("upcoming.schedules")!).Name);
        vm.NavigateCommand.Execute(MainViewModel.FilterPast);
        Flush(window);
        Assert.True(Single(live.Find("history.list")!).IsPast);
        Assert.NotNull(live.Find("active"));
        Click(window, live.Find("history.clear")!.GetVisualDescendants().OfType<Button>().Single());
        Assert.True(vm.IsDialogOpen);
        vm.CloseDialogCommand.Execute(null);
        vm.NavigateCommand.Execute(MainViewModel.FilterAll);
        Flush(window);
        Assert.True(Get<Grid>(window, "OriginalPages").IsVisible);
        Assert.Equal(before, File.ReadAllText(history));
        Assert.Equal(calls, backend.Calls);
        window.Close();
    });

    [Fact]
    public Task Studio_fixed_menu_recovers_an_empty_layout_and_confirms_leaving_for_another_theme() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var hidden = LayoutRegistry.Normalize(LayoutRegistry.Default.Select(m => m with { Hidden = true }));
        ThemeStore.Commit(services, ThemeProfile.Default with { Modules = hidden });
        var window = new MainWindow { Width = 1040, Height = 720 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        Flush(window);
        Assert.True(Get<Border>(window, "Vacant").IsEffectivelyVisible);
        Click(window, Get<Button>(Get<Sidebar>(window, "SideNavigation"), "NavSettings"));
        Assert.True(vm.IsSettings);
        Click(window, Get<Button>(window, "ThemeButton"));
        Click(window, Get<Button>(Get<ThemeOptions>(window, "ThemeMenu"), "CustomButton"));
        var studio = CurrentStudio(window);
        studio.PageChoice.SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.Home);
        Flush(window);
        Assert.True(Get<Border>(studio, "BlankBoard").IsEffectivelyVisible);
        Click(window, Get<Button>(studio, "ShowLibraryButton"));
        var catalogue = Get<StackPanel>(studio, "Catalogue");
        Click(window, catalogue.Children.OfType<Button>().First(b => b.Tag is ModuleSlot { Id: "clock" }));
        Assert.NotNull(Get<LayoutOverlay>(studio, "Board").Find("clock"));
        Assert.True(vm.ActiveProfile.Modules.All(m => m.Hidden));
        Click(window, Get<Button>(studio, "LeaveButton"));
        var menu = Get<StackPanel>(studio, "LeaveItems");
        var dark = menu.Children.OfType<Button>().Single(b => Equals(b.CommandParameter, "Dark"));
        Assert.Equal(vm.ChooseThemeCommand, dark.Command);
        dark.BringIntoView();
        Flush(window);
        Capture(window, "studio-leave");
        Click(window, dark);
        Assert.True(vm.ShowUnsaved);
        Assert.True(vm.IsCustomTheme);
        Click(window, Get<Button>(studio, "KeepButton"));
        Assert.False(vm.ShowUnsaved);
        Click(window, Get<Button>(studio, "ResetLayoutButton"));
        Assert.True(vm.Studio!.Draft.IsOriginal(LayoutPage.Home));
        Assert.True(vm.ActiveProfile.Modules.All(m => m.Hidden));
        Click(window, Get<Button>(studio, "LeaveButton"));
        var home = menu.Children.OfType<Button>().Single(b => Equals(b.CommandParameter, "All"));
        home.BringIntoView();
        Click(window, home);
        Assert.True(vm.ShowUnsaved);
        Click(window, Get<Button>(studio, "SaveExitButton"));
        Assert.True(vm.IsCustomTheme);
        Assert.True(vm.IsAll);
        Assert.True(vm.ActiveProfile.IsOriginal(LayoutPage.Home));
        Assert.True(Get<Grid>(window, "OriginalPages").IsVisible);
        Assert.Equal(0, backend.Calls);
        window.Close();
    });

    [Theory]
    [InlineData(1280, 840, 1, "zh-Hans")]
    [InlineData(1050, 680, 1.25, "en")]
    [InlineData(900, 620, 1.5, "ar")]
    [InlineData(680, 530, 1.75, "de")]
    [InlineData(420, 480, 2, "zh-Hans")]
    public Task Studio_pointer_drag_aligns_in_logical_units(int width, int height, double scale, string language)
        => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var window = new MainWindow { Width = width, Height = height };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.SelectedLanguage = UiText.Preference(language);
        window.SetRenderScaling(scale);
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        var board = Get<LayoutOverlay>(studio, "Board");
        if (width < 1010) Click(window, Get<Button>(studio, "CollapseButton"));
        Flush(window);
        var session = vm.Studio!;
        var start = board.Find("quick.wake")!;
        var end = board.Find("clock")!;
        var peer = ControlAutomationPeer.CreatePeerForElement(start)!;
        Assert.Equal(AutomationControlType.ListItem, peer.GetAutomationControlType());
        Assert.Equal("module.quick.wake", peer.GetAutomationId());
        Assert.Equal(UiText.Get("Wake"), peer.GetName());
        Assert.Empty(peer.GetChildren());
        var origin = AtPart(window, start, .5, .22);
        var target = AtPart(window, end, .5, .06);
        DragBetween(window, origin, target);
        Assert.Equal("quick.wake", session.Draft.Modules.First().Id);
        Assert.Equal("quick.wake", board.Placements.First().Slot.Id);
        Assert.Equal(0, backend.Calls);
        Press(window, PhysicalKey.Z, RawInputModifiers.Control);
        Assert.False(session.Dirty);
        Assert.Equal("clock", board.Placements.First().Slot.Id);
        Click(window, Get<Button>(studio, "StudioBack"));
        Assert.False(vm.IsCustomizing);
        Assert.True(vm.IsLightTheme);
        window.Close();
    });

    [Fact]
    public Task Studio_invalid_drop_escape_and_keyboard_moves_keep_independent_undo_steps() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var window = new MainWindow { Width = 1200, Height = 840 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        var board = Get<LayoutOverlay>(studio, "Board");
        var session = vm.Studio!;
        var original = session.Draft;
        var start = Centre(window, board.Find("quick.wake")!);
        var end = Centre(window, board.Find("quick.sleep")!);
        DragBetween(window, start, end, () =>
        {
            Assert.True(Get<Border>(studio, "Ghost").IsVisible);
            Press(window, PhysicalKey.Escape);
            Assert.False(Get<Border>(studio, "Ghost").IsVisible);
            Assert.False(vm.ShowUnsaved);
        });
        Assert.False(session.Dirty);
        Assert.False(session.CanUndo);
        Assert.Equal(7, board.Tiles.Count());
        Assert.False(board.Find("filter")!.IsVisible);
        Click(window, board.Find("quick.wake")!);
        Press(window, PhysicalKey.ArrowDown, RawInputModifiers.Alt);
        Assert.Equal("quick.wake", session.Draft.Modules[2].Id);
        Press(window, PhysicalKey.Z, RawInputModifiers.Control);
        Assert.True(session.Draft.Matches(original));
        Press(window, PhysicalKey.Y, RawInputModifiers.Control);
        Assert.Equal("quick.wake", session.Draft.Modules[2].Id);
        Press(window, PhysicalKey.Delete);
        Assert.True(session.Draft.Modules.Single(s => s.Id == "quick.wake").Hidden);
        Press(window, PhysicalKey.Z, RawInputModifiers.Control);
        Assert.False(session.Draft.Modules.Single(s => s.Id == "quick.wake").Hidden);
        Click(window, Get<Button>(studio, "ResetLayoutButton"));
        Assert.False(session.Dirty);
        Assert.False(vm.ShowUnsaved);
        Click(window, Get<Button>(studio, "StudioBack"));
        Assert.False(vm.IsCustomizing);
        Assert.Equal(0, backend.Calls);
        window.Close();
    });
}
