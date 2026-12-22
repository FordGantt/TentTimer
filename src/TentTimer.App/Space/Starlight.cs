using System.Diagnostics;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Media;
using Avalonia.Media.Immutable;
using Avalonia.VisualTree;

namespace TentTimer.App.Space;

/// <summary>Short, local feedback only. This layer never takes focus or intercepts pointer events.</summary>
internal sealed class Starlight : Control
{
    static readonly ImmutableSolidColorBrush Cyan = new ImmutableSolidColorBrush(0xff9eeaff);
    static readonly IPen Rim = new ImmutablePen(Cyan, 1.1);
    static readonly IPen Glint = new ImmutablePen(new ImmutableSolidColorBrush(0xffe8f9ff), 1.45);
    const double PulseSeconds = .39, BurstSeconds = .84;
    readonly List<Ripple> ripples = new(4);
    readonly record struct Ripple(double Start, Point Origin, RoundedRect Clip, double Size);
    Point burst;
    double burstStart = -1;
    bool requested;
    double time;
    readonly Stopwatch clock = Stopwatch.StartNew();

    public Starlight() => IsHitTestVisible = false;

    internal void Press(Button button, Point at)
    {
        if (button.TranslatePoint(default, this) is not { } offset) return;
        var area = new Rect(offset, button.Bounds.Size);
        if (!area.Contains(at) || area.Width <= 1 || area.Height <= 1) return;
        var shape = new RoundedRect(area, Math.Min(button.CornerRadius.TopLeft, area.Height / 2));
        if (ripples.Count >= 4) ripples.RemoveAt(0);
        ripples.Add(new(clock.Elapsed.TotalSeconds, at, shape, Math.Max(area.Width, area.Height) * .82));
        Request();
    }

    internal void Celebrate(Control target)
    {
        var spot = target.TranslatePoint(new Point(target.Bounds.Width * .78, target.Bounds.Height * .5), this);
        burst = target.IsEffectivelyVisible && spot is { } p && new Rect(Bounds.Size).Contains(p)
            ? p : new Point(Bounds.Width * .81, Math.Min(110, Bounds.Height * .2));
        burstStart = clock.Elapsed.TotalSeconds;
        Request();
    }

    void Request()
    {
        if (requested || TopLevel.GetTopLevel(this) is not { } owner) return;
        requested = true;
        owner.RequestAnimationFrame(_ =>
        {
            requested = false;
            if (ripples.Count == 0 && burstStart < 0) return;
            time = clock.Elapsed.TotalSeconds;
            for (var i = ripples.Count - 1; i >= 0; i--)
                if (time - ripples[i].Start > PulseSeconds) ripples.RemoveAt(i);
            if (time - burstStart > BurstSeconds) burstStart = -1;
            InvalidateVisual();
            if (ripples.Count != 0 || burstStart >= 0) Request();
        });
    }

    internal void Clear()
    {
        if (ripples.Count == 0 && burstStart < 0) return;
        ripples.Clear();
        burstStart = -1;
        InvalidateVisual();
    }

    public override void Render(DrawingContext context)
    {
        foreach (var pulse in ripples)
        {
            var t = SpaceTiming.Unit((time - pulse.Start) / PulseSeconds);
            var r = 4 + SpaceTiming.Out(t) * pulse.Size;
            using var clip = context.PushClip(pulse.Clip);
            using var alpha = context.PushOpacity(.22 * (1 - t));
            context.DrawEllipse(null, Rim, pulse.Origin, r, r);
            using var fill = context.PushOpacity(.55);
            context.DrawEllipse(Cyan, null, pulse.Origin, r, r);
        }
        if (burstStart < 0) return;
        var u = SpaceTiming.Unit((time - burstStart) / BurstSeconds);
        for (int i = 0; i < 22; i++)
        {
            var a = 2 * Math.PI * i / 22;
            var d = (42 + i * 43 % 54) * SpaceTiming.Out(u);
            var x = burst.X + Math.Cos(a) * d;
            var y = burst.Y + Math.Sin(a) * d * .68;
            var size = 1.4 + 2 * Math.Pow(Math.Sin(a * 3 + u * 5), 2);
            using var alpha = context.PushOpacity(Math.Sin(Math.PI * u));
            context.DrawLine(Glint, new Point(x, y - size), new Point(x, y + size));
            context.DrawLine(Rim, new Point(x - size, y), new Point(x + size, y));
        }
    }
}
