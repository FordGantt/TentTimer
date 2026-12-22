using System.Collections.Immutable;
using Avalonia;
using Avalonia.Automation;
using Avalonia.Automation.Peers;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Media;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.Core;

namespace TentTimer.App.Views;

/// <summary>Transparent hit targets over the actual page. This layer has no content of
/// its own and never contributes to the measure or arrange pass of the edited controls.</summary>
internal sealed class LayoutOverlay : Panel
{
    readonly Dictionary<string, LayoutHandle> tiles = [];
    readonly Dictionary<string, Rect> positions = [];
    readonly SelectionHandles handles;
    StudioSite? site;
    ModuleSlot? outlined;
    bool snap;

    public LayoutOverlay()
    {
        Background = Brushes.Transparent;
        handles = new SelectionHandles(this) { IsHitTestVisible = false };
    }

    public bool Free { get; private set; }
    public bool Snap => snap;
    public int ColumnCount => site?.Surface is Sidebar or FieldCanvas ? 1 : ModuleBoard.Columns(Bounds.Width);
    public double TrackWidth => Math.Max(1, (Bounds.Width + ModuleBoard.Gap) / ColumnCount);
    public IEnumerable<LayoutHandle> Tiles => tiles.Values;
    public LayoutHandle? Find(string? id) => id is null ? null : tiles.GetValueOrDefault(id);
    public IEnumerable<(ModuleSlot Slot, Rect Bounds)> Placements => Tiles
        .Where(t => positions.ContainsKey(t.Slot.Id)).Select(t => (t.Slot, positions[t.Slot.Id]));
    public Dictionary<string, Rect> Snapshot() => new(positions);
    public Rect? BoundsOf(ModuleSlot slot) =>
        positions.TryGetValue(CanvasLayout.Block(slot), out var r) ? r : null;

    public void Attach(StudioSite source, ImmutableArray<ModuleSlot> slots, LayoutPage page)
    {
        site = source;
        Free = CanvasLayout.IsFree(slots, page);
        Cursor = null;
        positions.Clear();
        tiles.Clear();
        Children.Clear();
        foreach (var slot in slots.Where(s => s.Page == page && !s.Hidden))
        {
            var handle = new LayoutHandle(slot, Free);
            tiles.Add(slot.Id, handle);
            Children.Add(handle);
        }
        Children.Add(handles);
        InvalidateVisual();
    }

    // Always read coordinates back from the mounted controls, including the native
    // default layout, outer card padding, scroll offsets and platform layout rounding.
    public void Synchronize()
    {
        if (site is null) return;
        bool changed = false;
        var current = new Dictionary<string, Rect>();
        foreach (var tile in Tiles)
        {
            var slot = tile.Slot;
            var key = CanvasLayout.Block(slot);
            var ctrl = tile.Target = site.Find(slot);
            var outer = site.Block?.Invoke(slot) ?? ctrl;
            var rect = Relative(ctrl);
            var box = Relative(outer);
            if (Free && site.Surface is FieldCanvas fields && fields.Frames.TryGetValue(key, out var frame))
                box = frame;
            if (slot.Group is null) rect = box;
            tile.IsVisible = rect.Width > 0 && rect.Height > 0;
            if (!tile.IsVisible) continue;
            if (tile.Position != rect)
            {
                tile.Position = rect;
                changed = true;
            }
            current[key] = current.TryGetValue(key, out var joined) ? joined.Union(box) : box;
        }
        if (!changed && positions.Count == current.Count &&
            current.All(p => positions.TryGetValue(p.Key, out var before) && before == p.Value)) return;
        positions.Clear();
        foreach (var pair in current) positions.Add(pair.Key, pair.Value);
        InvalidateMeasure();
        InvalidateVisual();
        handles.InvalidateVisual();

        Rect Relative(Control? target)
        {
            if (target is null || !target.IsEffectivelyVisible ||
                target.TranslatePoint(default, site.Surface) is not { } origin) return default;
            var bounds = new Rect(origin, target.Bounds.Size);
            // Native quick actions and the default sidebar scroll inside a larger
            // surface. Never give a scrolled-out action a hit target over the clock,
            // header or fixed footer.
            if (site.Surface == site.Viewport && target.FindAncestorOfType<ScrollViewer>() is { } nested &&
                nested.TranslatePoint(default, site.Surface) is { } clip)
                bounds = bounds.Intersect(new Rect(clip, nested.Bounds.Size));
            return bounds;
        }
    }

    protected override Size MeasureOverride(Size available)
    {
        foreach (var tile in Tiles) tile.Measure(tile.Position.Size);
        handles.Measure(available);
        return default;
    }

    protected override Size ArrangeOverride(Size size)
    {
        foreach (var tile in Tiles) tile.Arrange(tile.Position);
        handles.Arrange(new Rect(size));
        return size;
    }

    public double MinimumWidth(ModuleSlot slot) => Math.Min(Bounds.Width, Tiles
        .Where(t => CanvasLayout.Block(t.Slot) == CanvasLayout.Block(slot))
        .Max(t => CanvasLayout.MinimumWidth(t.Slot)));
    public double ContentHeight(ModuleSlot slot, double width) => site!.ContentHeight(slot, width);
    public void Project(IReadOnlyDictionary<string, Rect>? boxes, double height = 0) => site?.Project(boxes, height);

    public void Mark(string? selected, string? dragging = null, string? target = null)
    {
        outlined = Find(selected)?.Slot;
        var moving = Find(dragging)?.Slot;
        var landing = Find(target)?.Slot;
        foreach (var tile in Tiles)
        {
            var key = CanvasLayout.Block(tile.Slot);
            tile.Classes.Set("selected", tile.Slot.Id == selected);
            tile.Classes.Set("drop", landing is not null && key == CanvasLayout.Block(landing));
            tile.Classes.Set("moving", moving is not null && key == CanvasLayout.Block(moving));
            if (tile.ResizeHandle is { } grip) grip.IsVisible = tile.Slot.Id == selected;
        }
        handles.InvalidateVisual();
    }

    public void ShowGrid(bool enabled)
    {
        if (snap == enabled) return;
        snap = enabled;
        handles.InvalidateVisual();
    }

    void DrawGuides(DrawingContext context)
    {
        if (!Free || !snap || this.FindResource(ActualThemeVariant, "PrimaryBrush") is not IBrush ink) return;
        // Cut out occupied rectangles so the grid can never tint text or icons.
        var gaps = new GeometryGroup { FillRule = FillRule.EvenOdd };
        gaps.Children.Add(new RectangleGeometry(new Rect(Bounds.Size)));
        foreach (var box in positions.Values) gaps.Children.Add(new RectangleGeometry(box));
        using var clip = context.PushGeometryClip(gaps);
        DrawGrid(context, ink);
    }

    void DrawGrid(DrawingContext context, IBrush ink)
    {
        const double step = CanvasLayout.GridStep;
        for (int i = 0; i < 2; i++)
        {
            using var fade = context.PushOpacity(i == 0 ? .038 : .105);
            var pen = new Pen(ink, 1);
            var spacing = i == 0 ? step : 4 * step;
            for (var x = spacing; x < Bounds.Width; x += spacing)
                context.DrawLine(pen, new Point(x, 0), new Point(x, Bounds.Height));
            for (var y = spacing; y < Bounds.Height; y += spacing)
                context.DrawLine(pen, new Point(0, y), new Point(Bounds.Width, y));
        }
    }

    public (ModuleSlot? Slot, CanvasEdge Edge) Locate(Point point)
    {
        if (!Free) return (null, CanvasEdge.None);
        foreach (var (slot, rect) in Placements)
        {
            if (!rect.Contains(point)) continue;
            var dx = Math.Min(point.X - rect.X, rect.Right - point.X);
            var dy = Math.Min(point.Y - rect.Y, rect.Bottom - point.Y);
            var band = dx <= 14 && dy <= 14 ? 14 : 7;
            CanvasEdge edge = CanvasEdge.None;
            if (dx <= band) edge |= point.X < rect.Center.X ? CanvasEdge.Left : CanvasEdge.Right;
            if (dy <= band) edge |= point.Y < rect.Center.Y ? CanvasEdge.Top : CanvasEdge.Bottom;
            return (slot, edge);
        }
        return (null, CanvasEdge.None);
    }

    public void UpdateCursor(Point p)
    {
        if (!Free) return;
        var (slot, edge) = Locate(p);
        Cursor = slot is null ? null : CursorFor(edge);
    }

    static readonly Dictionary<StandardCursorType, Cursor> cursors = [];

    public Cursor CursorFor(CanvasEdge edge)
    {
        var type = edge switch
        {
            CanvasEdge.None => StandardCursorType.SizeAll,
            CanvasEdge.Left or CanvasEdge.Right => StandardCursorType.SizeWestEast,
            CanvasEdge.Top or CanvasEdge.Bottom => StandardCursorType.SizeNorthSouth,
            CanvasEdge.Left | CanvasEdge.Top => StandardCursorType.TopLeftCorner,
            CanvasEdge.Right | CanvasEdge.Top => StandardCursorType.TopRightCorner,
            CanvasEdge.Left | CanvasEdge.Bottom => StandardCursorType.BottomLeftCorner,
            _ => StandardCursorType.BottomRightCorner,
        };
        if (!cursors.TryGetValue(type, out var cursor)) cursors[type] = cursor = new Cursor(type);
        return cursor;
    }

    sealed class SelectionHandles(LayoutOverlay owner) : Control
    {
        public override void Render(DrawingContext context)
        {
            base.Render(context);
            owner.DrawGuides(context);
            if (!owner.Free || owner.outlined is not { } slot || owner.BoundsOf(slot) is not { } rect ||
                this.FindResource(ActualThemeVariant, "PrimaryBrush") is not IBrush ink ||
                this.FindResource(ActualThemeVariant, "SurfaceBrush") is not IBrush fill) return;
            var frame = rect.Deflate(1);
            var stroke = new Pen(ink, 2);
            context.DrawRectangle(null, stroke, frame, 18, 18);
            var x = frame.Left + 5;
            var y = frame.Top + 5;
            var r = frame.Right - 5;
            var b = frame.Bottom - 5;
            context.DrawEllipse(fill, stroke, new Point(x, y), 4, 4);
            context.DrawEllipse(fill, stroke, new Point(r, y), 4, 4);
            context.DrawEllipse(fill, stroke, new Point(x, b), 4, 4);
            context.DrawEllipse(fill, stroke, new Point(r, b), 4, 4);
            foreach (var center in new[] { new Point(frame.Center.X, frame.Top), new Point(frame.Center.X, frame.Bottom) })
                context.DrawRectangle(ink, null, new Rect(center.X - 12, center.Y - 2, 24, 4), 2, 2);
            foreach (var center in new[] { new Point(frame.Left, frame.Center.Y), new Point(frame.Right, frame.Center.Y) })
                context.DrawRectangle(ink, null, new Rect(center.X - 2, center.Y - 12, 4, 24), 2, 2);
        }
    }
}


internal sealed class LayoutHandle : Border
{
    protected override Type StyleKeyOverride => typeof(Border);
    public ModuleSlot Slot { get; }
    public Border? ResizeHandle { get; }
    public Rect Position { get; set; }
    public Control? Target { get; set; }

    public LayoutHandle(ModuleSlot slot, bool free)
    {
        Slot = slot;
        Focusable = true;
        AutomationProperties.SetAutomationId(this, "module." + slot.Id);
        AutomationProperties.SetName(this, UiText.Get(LayoutRegistry.Get(slot.Id).LabelKey));
        AutomationProperties.SetHelpText(this, UiText.Get(free ? "FreeHint" : "MoveHint"));
        Classes.Add("moduleChild");
        Classes.Add(free ? "floating" : "arrange");
        if (free) return;
        ResizeHandle = new Border { Classes = { "resizeHandle" }, Child = ModuleFactory.Symbol("Icon.Resize", 13) };
        ToolTip.SetTip(ResizeHandle, UiText.Get("ResizeHint"));
        Child = ResizeHandle;
    }

    protected override AutomationPeer OnCreateAutomationPeer() => new ModulePeer(this);

    sealed class ModulePeer(LayoutHandle owner) : ControlAutomationPeer(owner)
    {
        protected override AutomationControlType GetAutomationControlTypeCore() => AutomationControlType.ListItem;
        protected override IReadOnlyList<AutomationPeer> GetChildrenCore() => [];
        protected override bool IsControlElementCore() => true;
    }
}
