using Avalonia;
using TentTimer.App.Personalization;

namespace TentTimer.App.Views;

internal sealed partial class ModuleBoard
{
    IReadOnlyDictionary<string, Rect>? projected;
    IReadOnlyDictionary<string, Rect> positions = new Dictionary<string, Rect>();
    double measuredWidth, projectionHeight;
    public CanvasViewport Viewport { get; } = new();
    public bool Free { get; private set; }

    public double ContentHeight(ModuleSlot slot, double width)
    {
        var (card, first) = blocks.First(b => b.Slot.Id == CanvasLayout.Block(slot));
        // A list has its own scroll viewer. A short clock switches to its compact face.
        // All other blocks measure their full contents, including wrapped translations.
        var limit = first.Group is not null ? double.PositiveInfinity : LayoutRegistry.Get(first.Id).Kind switch
        {
            "schedules" => content[first.Id].Body.MinHeight + tiles[first.Id].VerticalPadding + 2,
            "clock" when first.Size != 1 => 124 + tiles[first.Id].VerticalPadding + 2,
            _ => double.PositiveInfinity
        };
        card.Measure(new Size(Math.Max(1, width), limit));
        return Math.Max(1, card.DesiredSize.Height);
    }

    double MeasureFree(double width)
    {
        measuredWidth = Math.Max(1, width);
        positions = projected ?? CanvasLayout.Arrange(measuredWidth, visibleSlots, ContentHeight, Viewport.Height);
        double bottom = 0;
        foreach (var (box, slot) in blocks)
        {
            var pos = positions[slot.Id];
            box.Measure(pos.Size);
            bottom = Math.Max(bottom, pos.Bottom);
        }
        return Math.Max(bottom, projected is null ? 0 : projectionHeight);
    }

    void ArrangeFree(double width)
    {
        if (Math.Abs(measuredWidth - width) > .01) MeasureFree(width);
        foreach (var (box, slot) in blocks) box.Arrange(positions[slot.Id]);
    }

    public void Project(IReadOnlyDictionary<string, Rect>? boxes, double height = 0)
    {
        projected = boxes;
        projectionHeight = height;
        InvalidateMeasure();
    }
}
