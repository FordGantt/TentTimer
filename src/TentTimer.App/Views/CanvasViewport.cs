using Avalonia.Controls;

namespace TentTimer.App.Views;

/// <summary>The visible room for a canvas is independent of its scrollable content size.</summary>
internal sealed class CanvasViewport
{
    ScrollViewer? scroll;
    Control? preceding;

    public void Observe(ScrollViewer container, Control canvas, Control? before = null)
    {
        scroll = container;
        preceding = before;
        container.SizeChanged += (_, _) => canvas.InvalidateMeasure();
        if (before is not null) before.SizeChanged += (_, _) => canvas.InvalidateMeasure();
    }

    public double Height
    {
        get
        {
            if (scroll is not { Bounds.Height: > 0, Content: Control content }) return double.PositiveInfinity;
            var margin = content.Margin;
            var occupied = preceding is { IsVisible: true } ? preceding.DesiredSize.Height : 0;
            return Math.Max(1, scroll.Bounds.Height - margin.Top - margin.Bottom - occupied);
        }
    }
}
