using Avalonia;
using Avalonia.Controls;
using TentTimer.App.Personalization;

namespace TentTimer.App.Views;

/// <summary>
/// Keep the original vertical flow until this page has saved coordinates. Arrange the live controls
/// in their actual layout slots so focus, scrolling and pointer input share the same geometry.
/// </summary>
internal sealed class FieldCanvas : StackPanel
{
    public CanvasViewport Viewport { get; } = new();
    IReadOnlyList<ModuleSlot> slots = [];
    readonly Dictionary<string, Control[]> blocks = [];
    IReadOnlyDictionary<string, Rect> positions = new Dictionary<string, Rect>();
    double measuredWidth;
    IReadOnlyDictionary<string, Rect>? projection;
    double minimumExtent;
    public IReadOnlyDictionary<string, Rect> Frames => positions;

    public void Project(IReadOnlyDictionary<string, Rect>? boxes, double height)
    {
        projection = boxes;
        minimumExtent = height;
        InvalidateMeasure();
    }

    public double ContentHeight(ModuleSlot first, double width)
    {
        var size = new Size(width, double.PositiveInfinity);
        double height = 0;
        foreach (var child in blocks[CanvasLayout.Block(first)])
        {
            child.Measure(size);
            height += child.DesiredSize.Height;
        }
        return height;
    }

    internal void SetFrames(IReadOnlyList<ModuleSlot> visible, Func<string, Control> resolve)
    {
        projection = null;
        minimumExtent = 0;
        slots = visible;
        positions = new Dictionary<string, Rect>();
        blocks.Clear();
        // Navigation groups already have one shared host. Editor fields stay mounted individually
        // so that reflowing a group never resets text, validation, or the current selection.
        foreach (var group in slots.GroupBy(CanvasLayout.Block))
            blocks.Add(group.Key, group.Select(s => resolve(s.Id)).Distinct().ToArray());
        InvalidateMeasure();
    }

    protected override Size MeasureOverride(Size availableSize)
    {
        if (slots.Count == 0) return base.MeasureOverride(availableSize);
        var width = double.IsFinite(availableSize.Width) ? availableSize.Width : base.MeasureOverride(availableSize).Width;
        MeasureBlocks(width);
        return new Size(width, Math.Max(minimumExtent, positions.Values.Max(box => box.Bottom)));
    }

    void MeasureBlocks(double width)
    {
        measuredWidth = width;
        positions = projection ?? CanvasLayout.Arrange(width, slots, ContentHeight, Viewport.Height);
        if (projection is not null)
            foreach (var slot in slots.DistinctBy(CanvasLayout.Block))
                ContentHeight(slot, projection[CanvasLayout.Block(slot)].Width);
    }

    protected override Size ArrangeOverride(Size finalSize)
    {
        if (slots.Count == 0) return base.ArrangeOverride(finalSize);
        if (finalSize.Width != measuredWidth) MeasureBlocks(finalSize.Width);
        foreach (var (id, box) in positions)
        {
            var children = blocks[id];
            var extra = Math.Max(0, box.Height - children.Sum(c => c.DesiredSize.Height)) / children.Length;
            var top = box.Top;
            foreach (var child in children)
            {
                var height = child.DesiredSize.Height + extra;
                child.Arrange(new Rect(box.Left, top, box.Width, height));
                top += height;
            }
        }
        return finalSize;
    }
}
