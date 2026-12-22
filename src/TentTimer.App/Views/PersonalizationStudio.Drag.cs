using System.Collections.Immutable;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Threading;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.Core;

namespace TentTimer.App.Views;

public partial class PersonalizationStudio
{
    sealed class DragState(IPointer pointer, ModuleSlot slot, Point start, bool library, bool resize,
        ImmutableArray<ModuleSlot> original, (ModuleSlot Slot, Rect Bounds)[] snapshot)
    {
        public readonly IPointer Pointer = pointer;
        public readonly ModuleSlot Item = slot;
        public readonly Point Origin = start;
        public readonly bool Library = library;
        public readonly bool Resize = resize;
        public readonly ImmutableArray<ModuleSlot> Original = original;
        public readonly (ModuleSlot Slot, Rect Bounds)[] Snapshot = snapshot;
        public ImmutableArray<ModuleSlot> Candidate = original;
        public Point Last = start;
        public bool Moving, Valid;
        public bool Free, Shift, Added;
        public Point LocalStart;
        public Size Extent;
        public CanvasGesture? Gesture;
        public ImmutableArray<ModuleSlot> Working = original;
    }

    DragState? drag;
    readonly DispatcherTimer scrollTimer = new() { Interval = TimeSpan.FromMilliseconds(24) };
    double scrollSpeed;

    void WireDrag()
    {
        Board.AddHandler(PointerPressedEvent, StartDrag, RoutingStrategies.Tunnel);
        Catalogue.AddHandler(PointerPressedEvent, StartDrag, RoutingStrategies.Tunnel);
        StudioRoot.PointerMoved += MoveDrag;
        StudioRoot.PointerReleased += EndDrag;
        StudioRoot.PointerCaptureLost += (_, e) =>
        {
            if (e.Source == StudioRoot && drag?.Pointer == e.Pointer) AbortDrag();
        };
        Board.AddHandler(GotFocusEvent, (_, e) =>
        {
            if (preview || e.Source is not LayoutHandle tile) return;
            if (selected != tile.Slot.Id) Select(tile.Slot.Id);
            if (e.NavigationMethod == NavigationMethod.Tab) tile.Target?.BringIntoView();
        });
        scrollTimer.Tick += (_, _) =>
        {
            if (drag is not { Moving: true } state || scrollSpeed == 0) { scrollTimer.Stop(); return; }
            if (site?.Scroll is not { } scroll) { scrollTimer.Stop(); return; }
            var previous = scroll.Offset;
            scroll.Offset = previous.WithY(previous.Y + scrollSpeed);
            if (scroll.Offset == previous) return;
            Dispatcher.UIThread.Post(() =>
            {
                if (drag == state) PreviewDrop(state);
            }, DispatcherPriority.Loaded);
        };
    }

    void StartDrag(object? sender, PointerPressedEventArgs e)
    {
        if (e.Handled || scrolling is not null || !connected || model.ShowUnsaved || preview || wallpaperOnly || panelMove is not null || drag is not null ||
            !e.GetCurrentPoint(StudioRoot).Properties.IsLeftButtonPressed || e.Source is not Visual source) return;
        var tile = source.FindAncestorOfType<LayoutHandle>(includeSelf: true);
        var entry = source.FindAncestorOfType<Button>(includeSelf: true);
        var local = e.GetPosition(Board);
        var (hit, edge) = sender == Board ? Board.Locate(local) : default;
        if (tile is null && hit is not null) tile = Board.Find(hit.Id);
        // A pointer press tunnels before the previous text box loses focus. Finish typing
        // against the old selection and reacquire the new tile after a possible reflow.
        if (tile is not null && coordinateTarget is not null)
        {
            var id = tile.Slot.Id;
            CommitPendingCoordinate();
            Board.UpdateLayout();
            tile = Board.Find(id);
        }
        var slot = tile?.Slot ?? entry?.Tag as ModuleSlot;
        if (slot is null || PinnedInHeader(slot.Id) || !LayoutRegistry.CanPlace(slot.Id, page)) return;
        if (Board.Free && !slot.Hidden && slot.Page == page && Board.BoundsOf(slot) is null) return;
        var resize = edge != CanvasEdge.None || tile?.ResizeHandle is { } handle && new Rect(handle.Bounds.Size).Contains(e.GetPosition(handle));
        var position = e.GetPosition(StudioRoot);
        drag = new DragState(e.Pointer, slot, position, tile is null, resize, session.Draft.Modules,
            Board.Placements.ToArray())
        {
            Free = Board.Free,
            Shift = e.KeyModifiers.HasFlag(KeyModifiers.Shift),
            LocalStart = local,
            Extent = Board.Free && !Board.Tiles.Any()
                ? new Size(Board.Bounds.Width, CanvasHeight) : Board.Bounds.Size,
        };
        if (Board.Free && !slot.Hidden && slot.Page == page)
        {
            drag.Gesture = CreateGesture(slot, edge);
            if (tile is not null) StudioRoot.Cursor = Board.CursorFor(edge);
        }
        e.Pointer.Capture(StudioRoot);
        e.Handled = true;
        if (tile is not null)
        {
            Select(slot.Id);
            tile.Focus();
        }
    }

    void MoveDrag(object? sender, PointerEventArgs e)
    {
        if (drag is not { } state || e.Pointer != state.Pointer) return;
        state.Last = e.GetPosition(StudioRoot);
        state.Shift = e.KeyModifiers.HasFlag(KeyModifiers.Shift);
        if (!state.Moving)
        {
            var threshold = state.Free ? 1 : 5;
            if (Point.Distance(state.Origin, state.Last) < threshold) return;
            state.Moving = true;
            var definition = LayoutRegistry.Get(state.Item.Id);
            GhostTitle.Text = UiText.Get(definition.LabelKey);
            GhostIcon.Data = Icon(state.Resize ? "Icon.Resize" : definition.IconKey);
            Ghost.IsVisible = true;
        }
        PreviewDrop(state);
        e.Handled = true;
    }

    void PreviewDrop(DragState state)
    {
        var point = StudioRoot.TranslatePoint(state.Last, CanvasScroll);
        var local = StudioRoot.TranslatePoint(state.Last, Board);
        var viewport = new Rect(CanvasScroll.Bounds.Size);
        bool inside = point.HasValue && local.HasValue && viewport.Contains(point.Value) &&
            !(StudioRoot.TranslatePoint(state.Last, ToolsLayer) is { } pTools && Workbench.Bounds.Contains(pTools));
        if (state.Free)
        {
            PreviewFree(state, inside, local.GetValueOrDefault(), point.GetValueOrDefault().Y, viewport.Height);
            return;
        }
        var next = state.Original;
        string? target = null;
        bool combine = false;
        string hint = "NotAllowed";
        scrollSpeed = 0;
        if (inside)
        {
            var slot = state.Item;
            var p = local!.Value;
            if (state.Resize)
            {
                var delta = state.Last - state.Origin;
                var step = (int)Math.Round(delta.X / Board.TrackWidth);
                var size = slot.Size + (int)Math.Round(delta.Y / 36);
                var span = step == 0 ? slot.Span : Math.Min(slot.Span, Board.ColumnCount) + step;
                next = LayoutOperations.Resize(next, slot.Id, span, size);
                hint = "ResizeHint";
            }
            else
            {
                (next, target, combine) = DropAt(state, p);
                hint = combine ? "DropGroup" : "DropInsert";
                UpdateAutoScroll(point!.Value.Y, viewport.Height);
            }
        }
        if (scrollSpeed == 0) scrollTimer.Stop();
        if (!next.SequenceEqual(state.Candidate))
        {
            state.Candidate = next;
            RenderLayout(next);
        }
        state.Valid = inside;
        Board.Mark(state.Item.Id, state.Item.Id, target);
        ShowGhost(state, UiText.Get(hint));
        LandingEdge.IsVisible = false;
        if (inside && !combine && !state.Resize)
            Dispatcher.UIThread.Post(() => ShowInsertion(state), DispatcherPriority.Loaded);
    }

    void UpdateAutoScroll(double y, double height)
    {
        const int edge = 36;
        scrollSpeed = y < edge ? -Math.Min(18, edge - y)
            : y > height - edge ? Math.Min(18, y - height + edge) : 0;
        if (scrollSpeed == 0) scrollTimer.Stop();
        else scrollTimer.Start();
    }

    void ShowGhost(DragState state, string hint)
    {
        GhostAction.Text = hint;
        Ghost.Classes.Set("invalid", !state.Valid);
        Ghost.Measure(Size.Infinity);
        // Prefer the side with space. While a drop is valid keep the measurement
        // inside the canvas so both the inspector and the pointer stay in view.
        var anchor = StudioRoot.TranslatePoint(state.Last, FloatLayer) ?? state.Last;
        var area = new Rect(FloatLayer.Bounds.Size);
        if (state.Free && state.Valid && CanvasScroll.TranslatePoint(default, FloatLayer) is { } start)
            area = new Rect(start, CanvasScroll.Bounds.Size).Deflate(6);
        Canvas.SetLeft(Ghost, Offset(anchor.X, area.Left, area.Right, Ghost.DesiredSize.Width));
        Canvas.SetTop(Ghost, Offset(anchor.Y, area.Top, area.Bottom, Ghost.DesiredSize.Height));

        static double Offset(double cursor, double start, double end, double length)
        {
            const double inset = 14;
            var preferred = cursor + inset + length <= end ? cursor + inset : cursor - inset - length;
            return Math.Clamp(preferred, start, Math.Max(start, end - length));
        }
    }

    void ShowInsertion(DragState state)
    {
        if (drag != state || !state.Valid || Board.Find(state.Item.Id) is not { } tile ||
            tile.TranslatePoint(default, CanvasScroll) is not { } start) return;
        LandingEdge.Width = tile.Bounds.Width;
        LandingEdge.Height = 4;
        Canvas.SetLeft(LandingEdge, start.X);
        Canvas.SetTop(LandingEdge, Math.Max(0, start.Y - 7));
        LandingEdge.IsVisible = true;
    }

    // Resolve against the starting cells, not the just-reflowed ones. A stationary pointer
    // cannot oscillate between two candidate positions while the other cards move aside.
    (ImmutableArray<ModuleSlot>, string?, bool) DropAt(DragState state, Point p)
    {
        var slot = state.Item;
        var source = state.Original;
        var cells = state.Snapshot;
        string? before = null;
        if (cells.Length != 0 && p.Y <= cells.Max(b => b.Bounds.Bottom) + 8)
        {
            var index = Enumerable.Range(0, cells.Length).MinBy(i => DistanceTo(cells[i].Bounds, p));
            var (target, bounds) = cells[index];
            if ((slot.Group ?? slot.Id) == (target.Group ?? target.Id)) return (source, null, false);
            double x = (p.X - bounds.X) / Math.Max(1, bounds.Width);
            double y = (p.Y - bounds.Y) / Math.Max(1, bounds.Height);
            if (x is > .23 and < .77 && y is > .26 and < .74)
            {
                if (slot.Hidden) source = LayoutOperations.Restore(source, slot.Id, page);
                return (LayoutOperations.Combine(source, slot.Id, target.Id), target.Id, true);
            }
            var after = y > .74 || y >= .26 && x >= .77;
            if (after) index++;
            if (index < cells.Length) before = cells[index].Slot.Id;
        }
        var candidate = slot.Hidden ? LayoutOperations.Restore(source, slot.Id, page, before) :
            LayoutOperations.Move(source, slot.Id, page, before);
        return (candidate, slot.Id, false);

        static double DistanceTo(Rect rect, Point point)
        {
            var dx = point.X - Math.Clamp(point.X, rect.Left, rect.Right);
            var dy = point.Y - Math.Clamp(point.Y, rect.Top, rect.Bottom);
            return dx * dx + dy * dy;
        }
    }

    void EndDrag(object? sender, PointerReleasedEventArgs e)
    {
        if (drag is not { } state || e.Pointer != state.Pointer) return;
        if (state.Moving)
        {
            state.Last = e.GetPosition(StudioRoot);
            state.Shift = e.KeyModifiers.HasFlag(KeyModifiers.Shift);
            PreviewDrop(state);
        }
        ReleasePointer(state);
        e.Handled = true;
        if (!state.Moving && state.Library) AddFromLibrary(state.Item);
        else if (state.Moving && state.Valid && !state.Candidate.SequenceEqual(state.Original))
        {
            selected = state.Item.Id;
            session.SetModules(state.Candidate);
            ShowTab(0);
            if (state.Free) Board.Find(selected)?.Focus();
            RevealSelected();
        }
        else if (state.Added) RefreshCanvas();
        else Board.Mark(selected);
    }

    void ReleasePointer(DragState state)
    {
        drag = null;
        if (state.Free)
        {
            Board.Project(null);
            StudioRoot.Cursor = null;
            Board.Cursor = null;
        }
        scrollTimer.Stop();
        LandingEdge.IsVisible = Ghost.IsVisible = false;
        if (state.Pointer.Captured == StudioRoot) state.Pointer.Capture(null);
    }

    void AbortDrag()
    {
        if (drag is not { } state) return;
        ReleasePointer(state);
        if (connected && state.Moving) RefreshCanvas();
    }
}
