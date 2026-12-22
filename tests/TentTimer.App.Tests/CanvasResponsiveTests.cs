using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Fact]
    public Task Free_substantial_window_changes_recover_a_low_card_without_writing_to_the_profile() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var window = new MainWindow { Width = 1280, Height = 920 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        SeedCanvas(vm.Studio!);
        Panel board = Get<LayoutOverlay>(studio, "Board");
        Flush(window);
        Point Client(Point point) => OnBoard(window, board, point);
        Rect Box() => Frame(board, "quick.wake");
        DragBetween(window, Client(Box().Center),
            Client(new Point(board.Bounds.Width - 7, board.Bounds.Height - 7)));
        var pinned = Box();
        var draft = vm.Studio!.Draft;
        Assert.True(pinned.Top >= 525);
        void CheckBounds()
        {
            InsideCanvas(board);
            Assert.True(Box().Bottom <= window.LiveBoard.Viewport.Height + 1, $"{Box()} / {window.LiveBoard.Viewport.Height}");
            Assert.True(Box().Right <= board.Bounds.Width + 1);
        }
        var sizes = new[] { (1000, 680, 1.25), (840, 540, 1.5), (640, 530, 1.75), (420, 480, 2), (1280, 920, 1) };
        foreach (var (width, height, scaling) in sizes)
        {
            window.Width = width;
            window.Height = height;
            window.SetRenderScaling(scaling);
            Flush(window);
            CheckBounds();
            var from = Client(Box().Center);
            DragBetween(window, from, from - new Point(13, 0));
            Assert.InRange(Box().Right, board.Bounds.Width - 15, board.Bounds.Width - 11);
            Press(window, PhysicalKey.Z, RawInputModifiers.Control);
            Assert.True(draft.Matches(vm.Studio!.Draft));
        }
        Assert.Equal(pinned, Box());
        Click(window, Get<Button>(studio, "StudioSave"));
        vm.DismissCommand.Execute(null);
        board = Get<ModuleBoard>(window, "LiveBoard");
        foreach (var (width, height, scaling) in sizes)
        {
            window.Width = width;
            window.Height = height;
            window.SetRenderScaling(scaling);
            Flush(window);
            CheckBounds();
            Assert.True(draft.Matches(vm.ActiveProfile));
            var button = window.LiveBoard.Find("quick.wake")!.GetVisualDescendants().OfType<Button>().Single();
            Click(window, button);
            Assert.True(vm.IsEditorOpen);
            vm.CancelEditCommand.Execute(null);
            Flush(window);
        }
        Assert.Equal(0, backend.Calls);
        window.Close();
    });

    [Fact]
    public Task Free_each_page_can_change_mode_independently_with_real_reflow_and_no_clipped_neighbours() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var window = new MainWindow { Width = 1260, Height = 850 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        var editor = vm.Studio!;
        var board = Get<LayoutOverlay>(studio, "Board");
        var free = Get<ToggleButton>(studio, "FreeButton");
        var choice = Get<ComboBox>(studio, "PageChoice");
        foreach (var page in LayoutRegistry.Pages)
        {
            choice.SelectedIndex = LayoutRegistry.Pages.IndexOf(page);
            Flush(window);
            Assert.False(board.Free);
            Click(window, free);
            Assert.True(board.Free);
            Assert.All(board.Tiles, t => Assert.NotNull(t.Slot.Frame));
            Assert.False(vm.IsEditorOpen);
            InsideCanvas(board);
        }
        var state = editor.Draft;
        foreach (var (width, height, scaling) in new[] { (420, 480, 2d), (760, 540, 1.5), (1150, 700, 1.25), (1260, 850, 1) })
        {
            window.Width = width;
            window.Height = height;
            window.SetRenderScaling(scaling);
            Flush(window);
            foreach (var page in LayoutRegistry.Pages)
            {
                choice.SelectedIndex = LayoutRegistry.Pages.IndexOf(page);
                Flush(window);
                Assert.True(board.Free);
                InsideCanvas(board);
                Assert.True(state.Matches(editor.Draft));
                if (width == 760 && page == LayoutPage.Settings) Capture(window, "free-settings-760", scaling);
            }
        }
        Click(window, free);
        Assert.False(board.Free);
        foreach (var page in LayoutRegistry.Pages)
            Assert.Equal(page != LayoutPage.Editor, CanvasLayout.IsFree(editor.Draft.Modules, page));
        Click(window, Get<Button>(studio, "ResetLayoutButton"));
        Assert.False(board.Free);
        Assert.False(editor.Dirty);
        Assert.Equal(0, backend.Calls);
        vm.CancelStudioCommand.Execute(null);
        window.Close();
    });
}
