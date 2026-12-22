using Avalonia;

namespace TentTimer.App.Space;

internal static class SpaceTiming
{
    // The slow drift moves at most .1 DIP between idle updates. Taps and parallax use the frame clock.
    public const int ActiveMs = 16, IdleMs = 250, InactiveMs = 1000;
    public static int Cadence(bool focused, bool interacting) =>
        !focused ? InactiveMs : interacting ? ActiveMs : IdleMs;

    public static double Unit(double value) => Math.Clamp(value, 0, 1);

    public static double Ease(double t)
    {
        var x = Unit(t);
        return x * x * (3 - 2 * x);
    }

    public static double Out(double t) => 1 - Math.Pow(1 - Unit(t), 3);

    public static Vector Pointer(Point point, Size area) =>
        new(Math.Clamp(2 * point.X / Math.Max(1, area.Width) - 1, -1, 1),
            Math.Clamp(2 * point.Y / Math.Max(1, area.Height) - 1, -1, 1));
}
