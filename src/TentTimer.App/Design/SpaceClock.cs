using Avalonia;
using Avalonia.Media;

namespace TentTimer.App.Design;

// This decoration shares ScheduleClock's drawing pass. The ticks and hands still
// use the original clock and time, and the dial needs no animation clock of its own.
internal static class SpaceClock
{
    internal static void DrawOrbit(DrawingContext context, Func<string, IBrush> colour)
    {
        var ice = colour("Sun");
        var lilac = colour("Cloud");
        var ring = colour("ClockRing");
        var white = colour("ClockHand");

        void Satellite(IBrush fill, Point at, double radius)
        {
            using (context.PushOpacity(.15))
                context.DrawEllipse(fill, null, at, radius * 2.3, radius * 2.3);
            context.DrawEllipse(fill, null, at, radius, radius);
        }

        // The orbit is foreshortened. Its near and far nodes sit at opposite
        // sides of the dial with a second, fainter orbit on an inclined plane.
        using (context.PushTransform(Matrix.CreateRotation(-.32)))
        {
            using (context.PushOpacity(.5))
                context.DrawEllipse(null, new Pen(ice, 1), default, 112, 32);
            Satellite(lilac, new(112, 0), 3.3);
            Satellite(ice, new(-97, -16), 1.8);
        }
        using (context.PushTransform(Matrix.CreateRotation(.44)))
        {
            using (context.PushOpacity(.36))
                context.DrawEllipse(null, new Pen(lilac, 1), default, 102, 48);
            Satellite(ring, new(-102, 0), 4.8);
            Satellite(white, new(88, -24), 2);
        }
        Satellite(white, new(-111, -11), 1.4);
        Satellite(lilac, new(-96, 56), 1);
        Satellite(ice, new(112, 29), 1.5);

        using (context.PushOpacity(.09))
            context.DrawEllipse(ring, null, default, 76, 76);
        using (context.PushOpacity(.48))
            context.DrawEllipse(null, new Pen(ring, 1), default, 71, 71);
        context.DrawEllipse(colour("Canvas"), new Pen(ring, 2), default, 64, 64);
        Satellite(ice, new(-50.2, -50.2), 2.8);
    }
}
