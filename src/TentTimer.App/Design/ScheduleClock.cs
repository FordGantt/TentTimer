using Avalonia;
using Avalonia.Controls;
using Avalonia.Media;
using TentTimer.App.ViewModels;

namespace TentTimer.App.Design;

/// <summary>A scalable local clock. The hands use the exact same instant as the adjacent time.</summary>
public sealed class ScheduleClock : Control
{
    public static readonly StyledProperty<TimeSpan> TimeProperty =
        AvaloniaProperty.Register<ScheduleClock, TimeSpan>(nameof(Time));

    public TimeSpan Time
    {
        get => GetValue(TimeProperty);
        set => SetValue(TimeProperty, value);
    }

    static ScheduleClock() => AffectsRender<ScheduleClock>(TimeProperty);

    public ScheduleClock()
    {
        IsHitTestVisible = false;
        ActualThemeVariantChanged += (_, _) => InvalidateVisual();
    }

    public override void Render(DrawingContext context)
    {
        base.Render(context);
        var scale = Math.Min(Bounds.Width / 250, Bounds.Height / 158);
        if (scale <= 0) return;
        using var transform = context.PushTransform(Matrix.CreateScale(scale, scale) *
            Matrix.CreateTranslation(Bounds.Width / 2, Bounds.Height / 2));
        IBrush Colour(string key) =>
            this.FindResource(ActualThemeVariant, key + "Brush") as IBrush ?? Brushes.Transparent;
        void Circle(IBrush brush, Point centre, double radius) =>
            context.DrawEllipse(brush, null, centre, radius, radius);

        static Point Polar(double turn, double length) =>
            new(Math.Sin(Math.Tau * turn) * length, -Math.Cos(Math.Tau * turn) * length);

        if (ActualThemeVariant == Appearance.SpaceVariant)
            SpaceClock.DrawOrbit(context, Colour);
        else
        {
            var cloud = Colour("Cloud");
            Circle(Colour("Sun"), new(-103, -18), 15);
            context.DrawRectangle(cloud, null, new Rect(-123, -12, 43, 10), 5, 5);
            context.DrawRectangle(cloud, null, new Rect(77, 25, 35, 9), 5, 5);
            Circle(Colour("ClockRing"), default, 72);
        }
        Circle(Colour("ClockFace"), default, 60);
        var ticks = Colour("ClockTicks");
        for (int i = 0; i < 12; i++) Circle(ticks, Polar(i / 12d, 49), 2);
        var hand = Colour("ClockHand");
        context.DrawLine(new Pen(hand, 6, lineCap: PenLineCap.Round), default, Polar(Time.TotalMinutes / 720, 30));
        context.DrawLine(new Pen(hand, 4, lineCap: PenLineCap.Round), default, Polar(Time.Minutes / 60d, 42));
        Circle(hand, default, 5);
    }
}
