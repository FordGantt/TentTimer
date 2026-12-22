using System.Collections.Immutable;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Interactivity;
using Avalonia.Input;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;

namespace TentTimer.App.Views;

public partial class PersonalizationStudio
{
    internal void OnHostResized()
    {
        if (!connected) return;
        if (drag is not null) AbortDrag();
        ReleasePanel();
        ReleaseScroll();
        if (EditingNavigation && site is not null &&
            ReferenceEquals(site.Scroll, owner.CompactNav.NavigationScroll) != owner.Classes.Contains("phone"))
        {
            if (PinnedInHeader(selected)) selected = null;
            RefreshCanvas();
            RefreshInspector();
        }
        PositionPanel();
    }

    void RenderLayout(ImmutableArray<ModuleSlot> slots, bool forceModules = false)
    {
        var draft = session.Draft with { Modules = slots };
        site = owner.RenderDraft(draft, page, forceModules);
        Board.Attach(site, slots, page);
        Board.Mark(selected);
        BlankBoard.IsVisible = !Board.Tiles.Any();
    }

    ImmutableArray<ModuleSlot> BeginFree()
    {
        // The untouched page may have conditional, native rows. Materialize all
        // editable blocks in the real content host before taking their initial sizes.
        var draft = session.Draft;
        if (page is LayoutPage.Navigation or LayoutPage.Editor)
        {
            // The free version adds padding to form fields and a gap between rows.
            // First measure those exact controls in their free styles, then place each
            // block in the existing order. Overlapping automatic rows must not swap.
            var probe = draft.Modules.Select(s => s.Page == page && !s.Hidden
                ? s with { Frame = new CanvasBox(0, 0, 1, 1, 1) } : s).ToImmutableArray();
            RenderLayout(probe);
            owner.UpdateLayout();
            var fields = (FieldCanvas)site!.Surface;
            var rowWidth = Math.Max(1, fields.Bounds.Width);
            var frames = new Dictionary<string, Rect>();
            double y = 0;
            foreach (var item in Active.DistinctBy(CanvasLayout.Block))
            {
                var key = CanvasLayout.Block(item);
                if (!fields.Frames.TryGetValue(key, out var measured)) continue;
                frames[key] = new Rect(0, y, rowWidth, measured.Height);
                y += measured.Height + CanvasLayout.GridStep;
            }
            if (frames.Count == 0) RenderLayout(draft.Modules);
            return CanvasLayout.Store(draft.Modules, page, frames, rowWidth);
        }
        if (draft.IsOriginal(page)) RenderLayout(draft.Modules, forceModules: true);
        owner.UpdateLayout();
        Synchronize(this, EventArgs.Empty);
        var width = Math.Max(1, site!.Surface.Bounds.Width);
        return CanvasLayout.Store(draft.Modules, page, Board.Snapshot(), width);
    }

    double CanvasHeight => site is { Height: > 0 } s && double.IsFinite(s.Height)
        ? s.Height : Math.Max(1, CanvasScroll.Bounds.Height);

    void Synchronize(object? sender, EventArgs args)
    {
        if (!connected || wallpaperOnly || site is null || !site.Surface.IsEffectivelyVisible ||
            site.Viewport.TranslatePoint(default, EditingLayer) is not { } port ||
            site.Surface.TranslatePoint(default, site.Viewport) is not { } content) return;
        var viewport = site.Viewport.Bounds.Size;
        var size = site.Surface.Bounds.Size;
        Position(CanvasScroll, port, viewport);
        Position(Board, content, new Size(size.Width, Math.Max(size.Height, CanvasHeight)));
        if (BlankBoard.IsVisible)
        {
            BlankBoard.MaxWidth = Math.Max(1, viewport.Width - 12);
            Canvas.SetLeft(BlankBoard, Math.Max(0, (viewport.Width - BlankBoard.Bounds.Width) / 2));
            Canvas.SetTop(BlankBoard, Math.Max(0, (viewport.Height - BlankBoard.Bounds.Height) / 2));
        }
        Board.Synchronize();
        RefreshCoordinates();

        static void Position(Control item, Point position, Size extent)
        {
            Canvas.SetLeft(item, position.X);
            Canvas.SetTop(item, position.Y);
            item.Width = extent.Width;
            item.Height = extent.Height;
        }
    }

    sealed record ScrollDrag(IPointer Pointer, ScrollViewer Scroll, double Start, double Offset, double UnitsPerDip);
    ScrollDrag? scrolling;

    void WireScrolling()
    {
        StudioRoot.PointerWheelChanged += ScrollPreview;
        StudioRoot.AddHandler(PointerPressedEvent, StartScroll, RoutingStrategies.Tunnel);
        StudioRoot.PointerMoved += (_, e) =>
        {
            if (scrolling is not { } move || move.Pointer != e.Pointer) return;
            var offset = move.Offset + (e.GetPosition(StudioRoot).Y - move.Start) * move.UnitsPerDip;
            move.Scroll.Offset = move.Scroll.Offset.WithY(offset);
            e.Handled = true;
        };
        StudioRoot.PointerReleased += (_, e) =>
        {
            if (scrolling?.Pointer != e.Pointer) return;
            ReleaseScroll();
            e.Handled = true;
        };
        StudioRoot.PointerCaptureLost += (_, e) =>
        {
            if (e.Source == StudioRoot && scrolling?.Pointer == e.Pointer) scrolling = null;
        };
    }

    void ReleaseScroll()
    {
        var pointer = scrolling?.Pointer;
        scrolling = null;
        if (pointer?.Captured == StudioRoot) pointer.Capture(null);
    }

    ScrollViewer? ScrollAt(PointerEventArgs e)
    {
        if (!connected || site is null || model.ShowUnsaved || wallpaperOnly || e.Handled ||
            drag is not null || panelMove is not null || Workbench.Bounds.Contains(e.GetPosition(ToolsLayer)) ||
            !new Rect(site.Viewport.Bounds.Size).Contains(e.GetPosition(site.Viewport))) return null;
        // The scene is protected against clicks. Only the actual viewport under
        // the pointer is allowed to scroll, including nested lists in preview.
        if (site.Scroll is not null && !preview) return site.Scroll;
        return site.Surface.GetVisualDescendants().OfType<ScrollViewer>()
            .LastOrDefault(s => s.IsEffectivelyVisible && s.Extent.Height > s.Viewport.Height &&
                new Rect(s.Bounds.Size).Contains(e.GetPosition(s))) ?? site.Scroll;
    }

    void ScrollPreview(object? sender, PointerWheelEventArgs e)
    {
        if (ScrollAt(e) is not { } scroll) return;
        scroll.Offset = scroll.Offset.WithY(scroll.Offset.Y - e.Delta.Y * 56);
        e.Handled = true;
    }

    void StartScroll(object? sender, PointerPressedEventArgs e)
    {
        if (scrolling is not null || !e.GetCurrentPoint(StudioRoot).Properties.IsLeftButtonPressed ||
            ScrollAt(e) is not { } scroll || scroll.Extent.Height <= scroll.Viewport.Height) return;
        // Use the measured track/thumb (including its minimum size). Do not forward
        // raw clicks to the scene, where they could activate a schedule or a setting.
        var track = scroll.GetVisualDescendants().OfType<Track>().FirstOrDefault(t =>
            t.IsEffectivelyVisible && t.TemplatedParent is ScrollBar { Name: "PART_VerticalScrollBar" }
            && t.FindAncestorOfType<ScrollViewer>() == scroll && new Rect(t.Bounds.Size).Contains(e.GetPosition(t)));
        if (track?.Thumb is not { } thumb) return;
        var y = e.GetPosition(track).Y;
        var travel = track.Bounds.Height - thumb.Bounds.Height;
        if (y < thumb.Bounds.Top || y > thumb.Bounds.Bottom)
        {
            var step = y < thumb.Bounds.Top ? -scroll.Viewport.Height : scroll.Viewport.Height;
            scroll.Offset = scroll.Offset.WithY(scroll.Offset.Y + step);
        }
        else if (travel > 0)
        {
            scrolling = new(e.Pointer, scroll, e.GetPosition(StudioRoot).Y,
                scroll.Offset.Y, (scroll.Extent.Height - scroll.Viewport.Height) / travel);
            e.Pointer.Capture(StudioRoot);
        }
        e.Handled = true;
    }
}
