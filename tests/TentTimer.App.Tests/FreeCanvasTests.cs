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
    static Rect Frame(Panel board, string id) => Placements(board).Single(s => s.Slot.Id == id).Bounds;
    static Point OnBoard(Window window, Panel board, Point point) => board.TranslatePoint(point, window)!.Value;

    static IEnumerable<(ModuleSlot Slot, Rect Bounds)> Placements(Panel board) => board switch
    {
        LayoutOverlay edit => edit.Placements,
        ModuleBoard live => live.Placements,
        _ => throw new ArgumentOutOfRangeException(nameof(board))
    };

    static void InsideCanvas(Panel board)
    {
        var blocks = Placements(board).ToArray();
        foreach (var (slot, box) in blocks)
        {
            Assert.True(box.Left >= -1 && box.Top >= -1 && box.Right <= board.Bounds.Width + 1 &&
                box.Bottom <= board.Bounds.Height + 1 && box.Width > 0 && box.Height > 0,
                $"{slot.Id} outside {box} in {board.Bounds}");
            foreach (var (other, neighbor) in blocks)
                if (slot.Id != other.Id)
                    Assert.False(box.Intersects(neighbor), $"{slot.Id} {box} overlaps {other.Id} {neighbor}");
        }
    }

    [Fact]
    public Task Free_canvas_drag_repositions_at_arbitrary_points_and_preserves_live_commands() => session.Run(folder =>
    {
        var (services, _, backend, login) = Fixture(folder);
        var original = services.Settings;
        var window = new MainWindow { Width = 1260, Height = 850 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        var editor = vm.Studio!;
        var board = Get<LayoutOverlay>(studio, "Board");
        var free = Get<ToggleButton>(studio, "FreeButton");
        var snap = Get<ToggleButton>(studio, "SnapGrid");
        Assert.False(board.Free);
        Click(window, free);
        Assert.True(board.Free);
        Assert.True(editor.Dirty);
        Assert.True(snap.IsChecked);
        Assert.True(board.Snap);
        InsideCanvas(board);
        Capture(window, "free-initial");
        Click(window, snap);
        Assert.False(board.Snap);
        Assert.False(editor.Draft.SnapToGrid);
        Point Client(Point local) => OnBoard(window, board, local);
        Rect Box(string id) => Frame(board, id);
        var clock = Box("clock");
        var start = new Point(clock.Right - 3, clock.Center.Y);
        var previous = editor.Draft;
        DragBetween(window, Client(start), Client(new Point(411, start.Y)), () =>
        {
            Assert.Equal(previous, editor.Draft);
            Assert.True(Get<Border>(studio, "Ghost").IsEffectivelyVisible);
            Capture(window, "free-edge");
        });
        Assert.InRange(Box("clock").Width, 413, 415);
        InsideCanvas(board);

        var chip = Box("quick.wake");
        var target = new Point(461 + chip.Width / 2, 37 + chip.Height / 2);
        DragBetween(window, Client(chip.Center), Client(target), () =>
        {
            Assert.True(Get<Border>(studio, "Ghost").IsVisible);
            Capture(window, "free-moving");
        });
        var moved = Box("quick.wake");
        Assert.InRange(moved.X, 460, 462);
        Assert.InRange(moved.Y, 36, 38);
        InsideCanvas(board);
        Capture(window, "free-moved");
        var handle = moved.BottomRight - new Point(4, 4);
        DragBetween(window, Client(handle), Client(handle + new Point(23, 21)), () =>
        {
            var ghost = Get<Border>(studio, "Ghost");
            var scroll = Get<Canvas>(studio, "CanvasScroll");
            var pos = ghost.TranslatePoint(default, scroll)!.Value;
            Assert.True(ghost.IsVisible);
            Assert.True(pos.X >= 0 && pos.Y >= 0);
            Assert.True(pos.X + ghost.Bounds.Width <= scroll.Bounds.Width);
            Assert.True(pos.Y + ghost.Bounds.Height <= scroll.Bounds.Height);
        });
        var bigger = Box("quick.wake");
        Assert.InRange(bigger.Width - moved.Width, 22, 24);
        Assert.InRange(bigger.Height - moved.Height, 20, 22);
        Assert.Equal(moved.Position, bigger.Position);
        var saved = editor.Draft;
        Press(window, PhysicalKey.Z, RawInputModifiers.Control);
        Assert.Equal(moved, Box("quick.wake"));
        Press(window, PhysicalKey.Y, RawInputModifiers.Control);
        Assert.Equal(bigger, Box("quick.wake"));
        Assert.True(saved.Matches(editor.Draft));
        Click(window, free);
        Assert.False(board.Free);
        Press(window, PhysicalKey.Z, RawInputModifiers.Control);
        Assert.True(board.Free);
        Assert.Equal(bigger, Box("quick.wake"));
        Assert.Equal(original, services.Settings);
        Assert.False(vm.IsEditorOpen);
        Assert.False(vm.IsCustomTheme);
        Click(window, Get<Button>(studio, "PreviewButton"));
        Capture(window, "free-preview");
        Assert.True(board.Free);
        Assert.False(board.IsHitTestVisible);
        Assert.Equal(bigger, Box("quick.wake"));
        Click(window, Get<Button>(studio, "QuickSave"));
        vm.DismissCommand.Execute(null);
        Flush(window);
        var live = Get<ModuleBoard>(window, "LiveBoard");
        Assert.True(live.Free);
        Assert.False(vm.ActiveProfile.SnapToGrid);
        InsideCanvas(live);
        Assert.True(saved.Matches(vm.ActiveProfile));
        Capture(window, "free-live");
        var wakeButton = live.Find("quick.wake")!.GetVisualDescendants().OfType<Button>().Single();
        Click(window, wakeButton);
        Assert.True(vm.IsEditorOpen);
        vm.CancelEditCommand.Execute(null);
        Assert.Equal(0, backend.Calls);
        Assert.False(login.IsEnabled);
        window.Close();

        var again = new MainWindow { Width = 1260, Height = 850 };
        using var vm2 = new MainViewModel(services, new Updater(services.Log));
        again.DataContext = vm2;
        again.Show();
        Flush(again);
        Assert.True(saved.Matches(vm2.ActiveProfile));
        Assert.True(Get<ModuleBoard>(again, "LiveBoard").Free);
        vm2.CustomizeCommand.Execute(null);
        studio = CurrentStudio(again);
        board = Get<LayoutOverlay>(studio, "Board");
        Assert.Equal(bigger, Frame(board, "quick.wake"));
        Assert.False(Get<ToggleButton>(studio, "SnapGrid").IsChecked);
        Click(again, Get<Button>(studio, "ResetLayoutButton"));
        Assert.False(board.Free);
        Assert.True(vm2.Studio!.Draft.SnapToGrid);
        Click(again, Get<Button>(studio, "StudioBack"));
        Assert.True(vm2.ShowUnsaved);
        Click(again, Get<Button>(studio, "DiscardButton"));
        Assert.True(saved.Matches(vm2.ActiveProfile));
        Assert.Equal(0, backend.Calls);
        again.Close();
    });

    [Fact]
    public Task Free_clock_can_shrink_from_its_default_height_and_four_actions_stay_side_by_side() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var window = new MainWindow { Width = 1260, Height = 850 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.CustomizeCommand.Execute(null);
        var studio = CurrentStudio(window);
        var board = Get<LayoutOverlay>(studio, "Board");
        var editor = vm.Studio!;
        var width = board.Bounds.Width;
        var track = (width + 12) / 4;
        var i = 0;
        editor.SetModules([.. editor.Draft.Modules.Select(s => s with
        {
            Frame = s.Id switch
            {
                "clock" => new(0, 0, width, 168, width),
                "filter" => new(0, 269, width, 66, width),
                "schedules" => new(0, 351, width, 216, width),
                _ when s.Id.StartsWith("quick.", StringComparison.Ordinal) =>
                    new(i++ * track, 181, track - 12, 74, width),
                _ => null
            }
        })]);
        Flush(window);
        Rect Clock() => Frame(board, "clock");
        Point Client(Point p) => OnBoard(window, board, p);
        Assert.Equal(168, Clock().Height);
        var handle = new Point(Clock().Center.X, Clock().Bottom - 3);
        DragBetween(window, Client(handle), Client(handle - new Point(0, 29)));
        Assert.Equal(136, Clock().Height);
        Assert.Contains("dense", board.Find("clock")!.Target!.GetVisualDescendants().OfType<SchedulePage>().Single().Classes);
        var row = board.Placements.Where(p => p.Slot.Id.StartsWith("quick.", StringComparison.Ordinal)).ToArray();
        Assert.Equal(4, row.Length);
        Assert.All(row, p => Assert.Equal(181, p.Bounds.Top));
        var from = Client(new Point(Clock().Center.X, Clock().Bottom - 3));
        DragBetween(window, from, from + new Point(0, 32));
        Assert.Equal(168, Clock().Height);
        Assert.DoesNotContain("dense", board.Find("clock")!.Target!.GetVisualDescendants().OfType<SchedulePage>().Single().Classes);
        Click(window, board.Find("quick.sleep")!);
        InsideCanvas(board);
        Capture(window, "free-four");
        Click(window, Get<Button>(studio, "StudioSave"));
        vm.DismissCommand.Execute(null);
        Flush(window);
        var live = Get<ModuleBoard>(window, "LiveBoard");
        InsideCanvas(live);
        Assert.Equal(4, live.Placements.Count(p => p.Bounds.Top == 181));
        Assert.Equal(0, backend.Calls);
        window.Close();
    });
}
