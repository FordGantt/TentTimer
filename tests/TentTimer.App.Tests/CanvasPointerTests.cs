using System.Collections.Immutable;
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
    static void SeedCanvas(EditSession editor, bool snap = false)
    {
        var modules = LayoutRegistry.Default.Select(slot => slot.Page != LayoutPage.Home ? slot :
            slot.Id == "quick.wake" ? slot with { Frame = new CanvasBox(144, 128, 240, 150, 834) } :
            slot with { Hidden = true }).ToImmutableArray();
        editor.Change(editor.Draft with { Modules = modules, SnapToGrid = snap });
    }

    [Fact]
    public Task Free_edges_corners_snap_avoidance_and_cancel_work_with_actual_pointer_capture() => session.Run(folder =>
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
        SeedCanvas(editor);
        Flush(window);
        Point Client(Point p) => OnBoard(window, board, p);
        Rect Box() => Frame(board, "quick.wake");
        var initial = Box();
        foreach (var dx in new[] { -1, 0, 1 })
        foreach (var dy in new[] { -1, 0, 1 })
        {
            if (dx == 0 && dy == 0) continue;
            var a = new Point(initial.Center.X + dx * (initial.Width / 2 - 4),
                initial.Center.Y + dy * (initial.Height / 2 - 4));
            var end = a + new Point(dx * 17, dy * 11);
            DragBetween(window, Client(a), Client(end));
            var changed = Box();
            Assert.Equal(initial.Left + Math.Min(0, dx) * 17, changed.Left, 1);
            Assert.Equal(initial.Right + Math.Max(0, dx) * 17, changed.Right, 1);
            Assert.Equal(initial.Top + Math.Min(0, dy) * 11, changed.Top, 1);
            Assert.Equal(initial.Bottom + Math.Max(0, dy) * 11, changed.Bottom, 1);
            InsideCanvas(board);
            Press(window, PhysicalKey.Z, RawInputModifiers.Control);
            Assert.Equal(initial, Box());
        }
        DragBetween(window, Client(initial.Center), Client(initial.Center + new Point(1, 2)));
        var moved = Box();
        Assert.Equal(initial.X + 1, moved.X);
        Assert.Equal(initial.Y + 2, moved.Y);
        Click(window, Get<ToggleButton>(studio, "SnapGrid"));
        Assert.True(board.Snap);
        DragBetween(window, Client(moved.Center), Client(moved.Center + new Point(14, 17)));
        var aligned = Box();
        Assert.Equal(0, aligned.X % 8);
        Assert.Equal(0, aligned.Y % 8);
        var br = aligned.BottomRight - new Point(4, 4);
        DragBetween(window, Client(br), Client(br + new Point(17, 13)));
        Assert.Equal(0, Box().Right % 8);
        Assert.Equal(0, Box().Bottom % 8);
        var saved = editor.Draft;
        var start = Client(Box().Center);
        window.MouseDown(start, MouseButton.Left);
        window.MouseMove(start + new Point(31, 29), RawInputModifiers.LeftMouseButton);
        Flush(window);
        Assert.True(Get<Border>(studio, "Ghost").IsVisible);
        Press(window, PhysicalKey.Escape);
        window.MouseUp(start, MouseButton.Left);
        Flush(window);
        Assert.False(Get<Border>(studio, "Ghost").IsVisible);
        Assert.Same(saved, editor.Draft);

        DragBetween(window, Client(Box().Center), Client(new Point(1, 2)));
        Assert.Equal(default, Box().Position);
        DragBetween(window, Client(Box().Center), Client(new Point(board.Bounds.Width - 1, board.Bounds.Height - 3)));
        Assert.Equal(board.Bounds.Width, Box().Right, 1);
        Assert.Equal(board.Bounds.Height, Box().Bottom, 1);
        InsideCanvas(board);
        Assert.False(vm.IsEditorOpen);
        Assert.Equal(0, backend.Calls);
        vm.DiscardStudioCommand.Execute(null);
        window.Close();
    });

    [Fact]
    public Task Free_coordinates_flush_on_save_and_exit_and_keyboard_moves_selected_tile() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var window = new MainWindow { Width = 1260, Height = 850 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        var board = Get<LayoutOverlay>(studio, "Board");
        SeedCanvas(vm.Studio!);
        Flush(window);
        Rect Box() => Frame(board, "quick.wake");
        void Set(string field, string text, PhysicalKey? key)
        {
            var input = Get<TextBox>(studio, field + "Value");
            Click(window, input);
            Assert.True(input.IsFocused);
            input.Text = text;
            if (key != null) Press(window, key.Value);
            Flush(window);
        }
        Set("Left", "231", PhysicalKey.Enter);
        Assert.Equal(231, Box().Left);
        Set("Top", "121", PhysicalKey.Enter);
        Assert.Equal(121, Box().Top);
        Set("Width", "303", PhysicalKey.Enter);
        Assert.Equal(303, Box().Width);
        Set("Height", "187", PhysicalKey.Enter);
        Assert.Equal(187, Box().Height);
        Set("Left", "abc", PhysicalKey.Enter);
        Assert.Equal(231, Box().Left);
        Assert.Equal("231", Get<TextBox>(studio, "LeftValue").Text);
        Set("Top", "777", PhysicalKey.Escape);
        Assert.False(vm.ShowUnsaved);
        Assert.Equal(121, Box().Top);
        Press(window, PhysicalKey.ArrowRight);
        Assert.Equal(232, Box().X);
        Press(window, PhysicalKey.ArrowDown);
        Assert.Equal(122, Box().Y);
        Press(window, PhysicalKey.ArrowLeft, RawInputModifiers.Shift);
        Assert.Equal(302, Box().Width);
        Press(window, PhysicalKey.ArrowUp, RawInputModifiers.Shift);
        Assert.Equal(186, Box().Height);
        Set("Top", "88", null);
        Press(window, PhysicalKey.S, RawInputModifiers.Control);
        Assert.False(vm.IsCustomizing);
        Assert.Equal(88, vm.ActiveProfile.Modules.Single(s => s.Id == "quick.wake").Frame!.Y);
        vm.CustomizeCommand.Execute(null);
        studio = CurrentStudio(window);
        board = Get<LayoutOverlay>(studio, "Board");
        Assert.False(vm.Studio!.Dirty);
        Set("Top", "133", null);
        window.Close();
        Flush(window);
        Assert.True(window.IsVisible);
        Assert.True(vm.ShowUnsaved);
        Assert.Equal(133, Box().Y);
        Click(window, Get<Button>(studio, "KeepButton"));
        Assert.False(vm.ShowUnsaved);
        Set("Top", "154", null);
        vm.RequestExitStudio();
        Flush(window);
        Assert.True(vm.ShowUnsaved);
        Assert.Equal(154, Box().Y);
        Click(window, Get<Button>(studio, "DiscardButton"));
        Assert.Equal(88, vm.ActiveProfile.Modules.Single(s => s.Id == "quick.wake").Frame!.Y);
        Assert.Equal(0, backend.Calls);
        window.Close();
    });

    [Fact]
    public Task Free_library_drag_into_empty_canvas_group_split_and_hide_preserve_functionality() => session.Run(folder =>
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
        SeedCanvas(editor);
        Flush(window);
        Point Client(Point p) => OnBoard(window, board, p);
        var originalSize = Frame(board, "quick.wake").Size;
        Click(window, board.Find("quick.wake")!);
        Press(window, PhysicalKey.Delete);
        Assert.Empty(board.Tiles);
        Assert.True(board.Free);
        var open = Get<Button>(studio, "ShowLibraryButton");
        Click(window, open);
        var catalogue = Get<StackPanel>(studio, "Catalogue");
        Assert.True(catalogue.IsEffectivelyVisible);
        void Restore(string id, Point aim)
        {
            var item = catalogue.Children.OfType<Button>().Single(b => b.Tag is ModuleSlot m && m.Id == id);
            var before = editor.Draft;
            DragBetween(window, Centre(window, item), Client(aim), () =>
            {
                Assert.Same(before, editor.Draft);
                Assert.NotNull(board.Find(id));
                InsideCanvas(board);
            });
            Assert.False(editor.Draft.Modules.Single(s => s.Id == id).Hidden);
            var actual = Frame(board, id);
            Assert.InRange(Point.Distance(actual.Center, aim), 0, 2);
            InsideCanvas(board);
        }
        Restore("quick.wake", new Point(243, 181));
        Assert.Equal(originalSize, Frame(board, "quick.wake").Size);
        Click(window, Get<Button>(studio, "ComponentsTab"));
        Restore("quick.sleep", new Point(581, 164));
        // Selecting another card must finish a pending field edit before changing target.
        var yField = Get<TextBox>(studio, "TopValue");
        Click(window, yField);
        yField.Text = "103";
        Click(window, board.Find("quick.wake")!);
        Assert.Equal(103, Frame(board, "quick.sleep").Y);
        Press(window, PhysicalKey.Z, RawInputModifiers.Control);
        var start = Client(Frame(board, "quick.wake").Center);
        var end = Client(Frame(board, "quick.sleep").Center);
        var saved = editor.Draft;
        DragBetween(window, start, end);
        Assert.Equal(2, board.Placements.Count());
        Assert.Null(board.Find("quick.sleep")!.Slot.Group);
        Assert.InRange(Point.Distance(Frame(board, "quick.wake").Center, new Point(581, 164)), 0, 2);
        InsideCanvas(board);
        Press(window, PhysicalKey.Z, RawInputModifiers.Control);
        Assert.True(saved.Matches(editor.Draft));
        window.MouseDown(start, MouseButton.Left, RawInputModifiers.Shift);
        window.MouseMove(end, RawInputModifiers.LeftMouseButton | RawInputModifiers.Shift);
        Flush(window);
        window.MouseUp(end, MouseButton.Left, RawInputModifiers.Shift);
        Flush(window);
        var group = Assert.Single(board.Placements);
        Assert.NotNull(group.Slot.Group);
        Assert.Equal(board.Find("quick.wake")!.Slot.Group, board.Find("quick.sleep")!.Slot.Group);
        var from = group.Bounds.Center;
        DragBetween(window, Client(from), Client(from + new Point(-27, 73)));
        Assert.Equal(group.Bounds.Top + 73, board.Placements.Single().Bounds.Top);
        InsideCanvas(board);
        var split = Get<Button>(studio, "SplitButton");
        split.BringIntoView();
        Flush(window);
        Click(window, split);
        Assert.Equal(2, board.Placements.Count());
        Assert.All(board.Tiles, tile => Assert.Null(tile.Slot.Group));
        InsideCanvas(board);
        Assert.Equal(0, backend.Calls);
        Assert.False(vm.IsEditorOpen);
        vm.DiscardStudioCommand.Execute(null);
        window.Close();
    });
}
