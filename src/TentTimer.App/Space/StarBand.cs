using Avalonia;
using Avalonia.Controls;
using Avalonia.Media;
using Avalonia.Media.Immutable;
using Avalonia.Rendering.Composition;

namespace TentTimer.App.Space;

/// <summary>A shallow, transparent sky along the top of the window. No full-screen texture.</summary>
internal sealed class StarBand : Grid
{
    readonly Plane far = new(false), near = new(true);

    public StarBand()
    {
        ClipToBounds = true;
        Background = new LinearGradientBrush
        {
            StartPoint = new RelativePoint(.5, 0, RelativeUnit.Relative),
            EndPoint = new RelativePoint(.5, 1, RelativeUnit.Relative),
            GradientStops =
            [
                new(Color.FromUInt32(0xed1a1e39), 0),
                new(Color.FromUInt32(0xc0151b36), .36),
                new(Color.FromUInt32(0x00101931), 1)
            ]
        };
        Children.Add(far);
        Children.Add(near);
    }

    public void Sample(double time, Vector shift)
    {
        far.Place(1.65 * shift.X + 2 * Math.Sin(time * .095), 1.2 * shift.Y + Math.Sin(time * .13));
        near.Place(4.2 * shift.X + 3 * Math.Sin(time * .165), 2.8 * shift.Y + 1.8 * Math.Sin(time * .17),
            .88 + .12 * Math.Cos(time * .98));
    }

    // Each layer is rasterized only on resize or a DPI change. Movement and brightness
    // are composition properties, so no per-star draw commands are queued on each tick.
    sealed class Plane : Control
    {
        static readonly ImmutableSolidColorBrush[] Ink =
            (from colour in new uint[] { 0xffe6f2ff, 0xffb8d2ff, 0xfff7faff }
             from step in Enumerable.Range(0, 32)
             select new ImmutableSolidColorBrush(Color.FromUInt32(colour), step / 31d)).ToArray();
        readonly bool close;

        public Plane(bool close)
        {
            this.close = close;
            Margin = new Thickness(-10, -7);
            CacheMode = new BitmapCache();
        }

        public void Place(double x, double y, double opacity = 1)
        {
            // There is no interaction or layout to move. Change only this cached visual.
            if (ElementComposition.GetElementVisual(this) is not { } visual) return;
            visual.Translation = new Vector3D(x, y, 0);
            visual.Opacity = (float)opacity;
        }

        public override void Render(DrawingContext dc)
        {
            var size = Bounds.Size;
            if (size.Width < 1 || size.Height < 1) return;
            var random = new Random(close ? 1579 : 641);
            var count = (int)Math.Clamp(size.Width * size.Height / (close ? 2430 : 465), 8, close ? 160 : 900);
            for (var i = 0; i < count; i++)
            {
                var x = random.NextDouble();
                var y = random.NextDouble();
                var fade = 1 - SpaceTiming.Ease((y - .18) / .74);
                var brightness = fade * (close ? .76 + .24 * random.NextDouble() : .49 + .51 * random.NextDouble());
                var colour = random.Next(3) * 32 + (int)Math.Round(31 * brightness);
                var radius = close ? .79 + 1.18 * Math.Pow(random.NextDouble(), 2.4) : .35 + .46 * random.NextDouble();
                if (brightness < .04) continue;
                var point = new Point(x * size.Width, y * size.Height);
                dc.DrawEllipse(Ink[colour], null, point, radius, radius);
            }
        }
    }
}
